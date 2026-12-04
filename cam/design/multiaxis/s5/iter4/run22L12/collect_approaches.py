#!/usr/bin/env python3
"""Join the measured chronological handoffs to the frozen run 22L11 receipts."""
import csv
import json
import math
from collections import Counter
from pathlib import Path

ROOT = Path.cwd()
SCRATCH = Path("/tmp/s5-run22L12")
RUNS = ROOT / "cam/design/multiaxis/s5/iter4"
OUTPUT = RUNS / "run22L12"
FROZEN = RUNS / "run22L11"
WAVEFRONT = "tracker_region_fallback"
FINISHER = "tracker_wall_fallback"
SAMPLES = ("mold", "manifold")
OUTCOMES = ("reachable", "no_bordering_sweep", "domain", "protected", "stock",
            "load", "climb", "unresolved", "total", "has_bordering_sweep")
ARCHIVED_PATHS = Path("/tmp/s5-run49v/receipts/candidate-track-auto-on")
PATH_FIELDS = ("after_path", "pass_tags", "lead_tags", "link_tags", "path_exceptions", "fallbacks",
               "finish_stretches", "gaps", "incoming", "link_checks")
PATH_TIMES = {"cut_replay_ms", "departure_ms", "entry_ms", "family_order_ms", "recovery_ms",
              "routing_ms", "staged_arrival_ms", "wall_ms"}


def load_csv(path):
    with path.open(newline="") as stream:
        return list(csv.DictReader(stream))


def write_csv(name, rows):
    with (OUTPUT / name).open("w", newline="") as stream:
        writer = csv.DictWriter(stream, list(rows[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def events(sample):
    path = SCRATCH / "measure" / sample / "plan.log"
    return [json.loads(line.removeprefix("S5_APPROACH "))
            for line in path.read_text().splitlines() if line.startswith("S5_APPROACH ")]


def compare_plan(measured, frozen):
    actual, expected = (json.loads(path.read_text()) for path in (measured, frozen))
    for field in PATH_FIELDS:
        a, b = actual.get(field), expected.get(field)
        if field == "link_checks" and a is not None and b is not None:
            a, b = ({k: v for k, v in data.items() if k not in PATH_TIMES} for data in (a, b))
        if a != b:
            raise ValueError(f"path output differs in {measured}: {field}")


def main():
    archived = load_csv(FROZEN / "fallback-events.csv")
    finisher = load_csv(FROZEN / "wallfin-regions.csv")
    rows = []
    for sample in SAMPLES:
        measured_plan = SCRATCH / "measure" / sample / "plan"
        for path in sorted((ARCHIVED_PATHS / sample).glob("level-*-after.json")):
            compare_plan(measured_plan / path.name, path)
        measured = events(sample)
        for expected in (r for r in archived if r["sample"] == sample):
            key = sample, int(expected["level"]), int(expected["event"])
            frozen_identity = (key[1], expected["kind"], expected["frozen_notice"])
            position = [float(expected[coord]) for coord in ("x_mm", "y_mm")]
            matches = [row for row in measured
                       if (row["level"], row["kind"], row["reason"]) == frozen_identity
                       and math.dist(row["location_mm"], position) <= 1e-8]
            if len(matches) != 1:
                raise ValueError(f"{key}: expected one matching fallback, got {len(matches)}")
            actual = matches[0]
            measured.remove(actual)
            pieces = actual["pieces"]
            cell_area = actual["pitch_mm"] ** 2
            area = sum(p["cells"] for p in pieces) * cell_area
            if not math.isclose(area, float(expected["live_mm2"]), rel_tol=0, abs_tol=1e-8):
                raise ValueError(f"{key}: different handoff area {area}")
            if actual["kind"] == FINISHER:
                row = next(r for r in finisher if (r["sample"], int(r["level"]), int(r["event"])) == key)
                if len(pieces) != int(row["piece_count"]):
                    raise ValueError(f"{key}: different connected piece count")
            for index, piece in enumerate(pieces, 1):
                rows.append(dict(sample=key[0], level=key[1], event=key[2], piece=index,
                                 kind=actual["kind"], reason=actual["reason"], path_points=actual["path_points"],
                                 pitch_mm=actual["pitch_mm"], live_cells=piece["cells"], live_mm2=piece["cells"]*cell_area,
                                 bordering_starts=piece["bordering_starts"], outcome=piece["outcome"],
                                 witness_mm=json.dumps(piece["witness_mm"], separators=(",", ":")),
                                 first_chord_mm2=piece["first_chord_cells"]*cell_area))
        for row in measured:
            print(f"{sample} L{row['level']}: excluded handoff absent from its archived output",
                  row["kind"], row["reason"])
    write_csv("approach-pieces.csv", rows)
    by_event = {}
    for row in rows:
        key = row["sample"], row["level"], row["event"]
        by_event.setdefault(key, []).append(row)
    event_rows = []
    for (sample, level, event), pieces in by_event.items():
        by_outcome = Counter()
        by_area = Counter()
        for piece in pieces:
            by_outcome[piece["outcome"]] += 1
            by_area[piece["outcome"]] += piece["live_mm2"]
        outcome_columns = {
            f"{outcome}_{unit}": count[outcome]
            for outcome in OUTCOMES[:-2]
            for unit, count in (("pieces", by_outcome), ("mm2", by_area))
        }
        event_rows.append(dict(sample=sample, level=level, event=event,
                               kind=pieces[0]["kind"], reason=pieces[0]["reason"],
                               live_pieces=len(pieces), live_mm2=math.fsum(by_area.values()),
                               **outcome_columns))
    write_csv("approach-events.csv", event_rows)
    scopes = {
        "regional": lambda row: row["kind"] == WAVEFRONT,
        "wall_finisher": lambda row: row["kind"] == FINISHER,
        "specific_wall_refusals": lambda row: row["kind"] == FINISHER and row["reason"] !=
        "reachable wall stock remained after the tracker exhausted its offers",
    }
    summary = []
    for scope, includes in scopes.items():
        for sample in (*SAMPLES, "all"):
            scoped = [r for r in rows if includes(r) and (sample == "all" or r["sample"] == sample)]
            for outcome in OUTCOMES:
                group = [r for r in scoped if outcome in (r["outcome"], "total")
                         or (outcome == "has_bordering_sweep" and r["bordering_starts"] > 0)]
                summary.append(dict(scope=scope, sample=sample, outcome=outcome,
                                    events=len({(r["sample"], r["level"], r["event"]) for r in group}),
                                    pieces=len(group), mm2=math.fsum(r["live_mm2"] for r in group),
                                    first_chord_mm2=math.fsum(r["first_chord_mm2"] for r in group)))
    write_csv("approach-outcomes.csv", summary)
    print(*(r for r in summary if r["sample"] == "all"), sep="\n")


if __name__ == "__main__":
    main()
