"""Measure the fixed Mold L11 pinch and the run 20w replay receipts."""

import argparse
from collections import Counter
import csv
import json
from itertools import pairwise
from math import hypot
from pathlib import Path
import re


SAMPLES = ("bracket", "manifold", "mold")
ZERO_REPLAY = ("illegal_centre_chords", "protected_overlap_chords",
               "uncleared_link_chords", "non_climb_mm")


def read(path):
    return json.loads(path.read_text())


def mask(data, side):
    return {(x, y) for y, low, high in data[side]["spans"] for x in range(low, high)}


def components(cells):
    remaining = set(cells)
    while remaining:
        patch = [remaining.pop()]
        for x, y in patch:
            for neighbour in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)):
                if neighbour in remaining:
                    remaining.remove(neighbour)
                    patch.append(neighbour)
        yield set(patch)


def pinch(baseline, candidate):
    path = "wavefront-mold/residue-data/level-11.json"
    old, new = read(baseline / path), read(candidate / path)
    pitch = old["pitch_r"] * old["radius_mm"]
    for key in ("pitch_r", "radius_mm", "origin_r"):
        if old[key] != new[key]:
            raise ValueError(f"pinch grid changed: {key}")
    patch = max(components(mask(old, "patched") - mask(old, "kernel")), key=len)
    centres = tuple(
        old["radius_mm"] * old["origin_r"][axis]
        + pitch * (sum(p[axis] for p in patch) / len(patch) + 0.5)
        for axis in (0, 1)
    )
    if hypot(centres[0] - 51.044, centres[1] - 32.563) > pitch:
        raise ValueError(f"baseline pinch does not match the published patch: {centres}")
    return len(patch) * pitch**2, len(patch & mask(new, "patched")) * pitch**2


def lead_overlap(artifact, depth):
    """Count later fed lead chords with positive collinear overlap."""
    prior = []
    retraced = 0
    for tag in artifact["lead_tags"]:
        lo, hi = tag["first_chord"], tag["last_chord"]
        current = []
        for a, b in pairwise(artifact["after_path"][lo - 1:hi + 1]):
            if max(abs(p["z_chart_depth"] - depth) for p in (a, b)) > 1e-7:
                continue
            x, y = a["x"], a["y"]
            dx, dy = b["x"] - x, b["y"] - y
            length = hypot(dx, dy)
            if length <= 1e-9:
                continue
            if b["kind"] in ("Link", "Lead"):
                u, v = dx / length, dy / length
                for ax, ay, bx, by in prior:
                    ax, ay, bx, by = ax - x, ay - y, bx - x, by - y
                    if max(abs(u * ay - v * ax), abs(u * by - v * bx)) > 1e-8:
                        continue
                    t0, t1 = sorted((u * ax + v * ay, u * bx + v * by))
                    if min(t1, length) - max(t0, 0.0) > 1e-8:
                        retraced += 1
                        break
            current.append((x, y, b["x"], b["y"]))
        prior.extend(current)
    return retraced


def level_rows(root, name):
    directory = root / f"wavefront-{name}"
    check = read(directory / "after-camcheck.json")
    for row in read(directory / "metrics.json")["levels"]:
        index = row["level"]
        residue = read(directory / "residue-data" / f"level-{index}.json")
        for path, replay_key, cycle_key in (
            ("kernel", "before", "baseline_levels"), (root.name, "after", "levels")
        ):
            replay = row[replay_key]
            cycle = check[cycle_key][index]["cycle_split"]
            order = replay["orderliness"]
            artifact = read(directory / f"level-{index}-after.json") if path == root.name else None
            wavefront = (artifact or {}).get("wavefront") or {}
            starts = wavefront.get("open_starts", {}).get("wall_lead", 0)
            ends = wavefront.get("open_ends", {}).get("wall_lead", 0)
            yield dict(
                sample=name, level=index, path=path,
                residue_mm2=replay["reachable_residue_mm2"],
                strokes=len(residue["kernel" if path == "kernel" else "patched"]["passes"]),
                engagement_p50_deg=replay["engagement_p50_deg"],
                engagement_p95_deg=replay["engagement_p95_deg"],
                engagement_max_deg=replay["engagement_max_deg"],
                tiny_unexcepted=sum(t.get("exception") is None for t in order["tiny_moves"]),
                tiny_all=order["tiny_move_count"],
                posted_exact_stop_s=sum(cycle.values()),
                replay_blended_s=replay["est_cycle_s"],
                posted_exact_stop_cut_s=cycle["cutting_s"],
                replay_blended_cut_bucket_s=replay["cut_s"],
                posted_exact_stop_noncut_s=cycle["fed_links_s"] + cycle["rapid_s"],
                replay_blended_link_rapid_s=replay["link_s"] + replay["rapid_s"],
                wall_lead_starts=starts, wall_lead_ends=ends,
                coincident_fed_lead_chords=lead_overlap(artifact, row["depth"]) if artifact else 0,
            )


def zero_gates(directory):
    posted = read(directory / "after-camcheck.json")
    rows = read(directory / "metrics.json")["levels"]
    quality = posted["cutting_quality"]
    result = {
        "wrong_direction_moves": quality["wrong_direction_moves"],
        "engaged_link_moves": quality["engaged_link_moves"],
        "entry_violations": posted["entry_violations"],
        "rapid_collisions": sum(len(row["rapid_collisions"]) for row in posted["level_stock"]),
        "omitted_cuts": sum(posted["omitted_cut_chords"]),
        "omitted_entries": sum(posted["omitted_entry_chords"]),
        "unposted_reconstructed_cuts": sum(
            span["last_chord"] - span["first_chord"] + 1
            for row in posted["cut_chord_coverage"]
            for span in row["reconstructed_cut_moves_without_posted_motion"]
        ),
        "failed_rapid_certificates": sum(
            r["after"]["rapid_certificate_replay"]["failed_chords"] for r in rows
        ),
    }
    result.update((key, sum(r["after"]["verification"][key] for r in rows)) for key in ZERO_REPLAY)
    return result


def refusal_counts(log):
    counts = {}
    pattern = re.compile(
        r"s5_start_refusal level=(\d+) wall=(\w+) lift=(\w+) domain=(\w+) "
        r"margin_only=(\w+) ordinary_start=(\w+) reason=(.*)"
    )
    for line in log.read_text().splitlines():
        match = pattern.fullmatch(line)
        if match is None:
            continue
        index, wall, lift, domain, margin, ordinary, reason = match.groups()
        if wall == "true":
            continue
        row = counts.setdefault(int(index), Counter())
        row["failures"] += 1
        if reason == "front has no certified approach from cleared stock":
            row["approach_refusals"] += 1
            row["margin_witness"] += margin == "true"
            row["margin_witness_no_ordinary_start"] += margin == "true" and ordinary == "false"
            row["domain_witness"] += domain == "true"
    return counts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--trace", type=Path)
    parser.add_argument("--csv", type=Path, required=True)
    args = parser.parse_args()
    data = []
    for sample in SAMPLES:
        data.extend(level_rows(args.baseline, sample))
        data.extend(r for r in level_rows(args.candidate, sample) if r["path"] != "kernel")
        for run in (args.baseline, args.candidate):
            print(run.name, sample, zero_gates(run / f"wavefront-{sample}"))
        if args.trace:
            print("starts", sample, sorted(refusal_counts(
                args.trace / f"wavefront-{sample}/plan.log").items()))
    with args.csv.open("w", newline="") as handle:
        writer = csv.DictWriter(handle, fieldnames=data[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(data)
    print("L11 fixed pinch, before / after mm²", pinch(args.baseline, args.candidate))


if __name__ == "__main__":
    main()
