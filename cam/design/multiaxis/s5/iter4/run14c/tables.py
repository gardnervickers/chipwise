"""Format run 14c evidence from current and published S5 replays."""
import argparse
import json
from pathlib import Path


SAMPLES = {"bracket": 7, "manifold": 12, "mold": 18}
HISTORY = Path(__file__).resolve().parent.parent
PROTOTYPES = {"mold": 11, "manifold": 5}
METRICS = [
    "Posted cycle s", "Entry s", "Wrong direction mm", "Fed-link contact mm",
    "Reachable residue mm²", "Lifts", "Reversals", "Loaded chord crossings", "Plan ms",
]
PRECISION = (2, 2, 3, 3, 2, 0, 0, 0, 2)
REFERENCES = (
    "Values run kernel → run 13b → run 14a → run 14c. The kernel and run 14c "
    "columns use the current posted replay and independent comparison, including "
    "the same-run release plan timings. Historical values come from the published "
    "run 14a comparison. Non-cutting time is posted fed links plus rapids, including "
    "retracts in whichever bucket matches their command."
)


def read(path):
    with path.open() as source:
        return json.load(source)


def print_table(columns, rows):
    print("| " + " | ".join(columns) + " |")
    print("| " + " | ".join("---" for _ in columns) + " |")
    for row in rows:
        print("| " + " | ".join(map(str, row)) + " |")
    print()


def levels(data):
    return {row["level"]: row for row in data["levels"]}


def fmt(number, digits):
    return "—" if number is None else f"{number:.{digits}f}"


def series(digits, *values):
    return " → ".join(fmt(value, digits) for value in values)


def historical_rows():
    tables = {}
    section = None
    for line in (HISTORY / "run14a" / "report.md").read_text().splitlines():
        if line.startswith("## "):
            section = line[3:]
        if section and line.startswith("|") and " → " in line:
            label, *cells = [cell.strip() for cell in line.split("|")[1:-1]]
            if len(cells) >= len(METRICS) and all(" → " in c for c in cells[:len(METRICS)]):
                tables[section, label] = [c.split(" → ")[1:] for c in cells[:len(METRICS)]]
    return tables


def current_posted(planned):
    posted = planned.get("posted")
    if not posted:
        return (None, None, None, None)
    return (posted["total_s"], posted["cycle"]["entry_s"], posted["contact"]["wrong_direction_mm"], posted["contact"]["engaged_link_mm"])


def noncutting(cycle):
    return cycle["fed_links_s"] + cycle["rapid_s"]


def fields(new, reference, old_replays, idx=None):
    keys = (
        "reachable_residue_mm2", "lifts", "in_cut_reversals", "cut_crossings",
        "plan_wall_ms",
    )
    before, after = new["before"], new["after"]
    def current(data, kernel=False):
        metrics = [data.get(key) for key in keys]
        if kernel and idx is not None:
            metrics[-1] = data.get("kernel_level_ms")
        return (*current_posted(data), *metrics)

    comparisons = [
        " → ".join([fmt(kernel, digits), *history, fmt(candidate, digits)])
        for digits, kernel, history, candidate
        in zip(PRECISION, current(before, kernel=True), reference, current(after), strict=True)
    ]
    old_cycles = [
        replay["cycle_split"] if idx is None else levels(replay)[idx]["cycle_split"]
        for replay in old_replays
    ]
    posted_noncutting = lambda data: noncutting(data["posted"]["cycle"]) if data.get("posted") else None
    return [
        *comparisons,
        series(2, posted_noncutting(before), *map(noncutting, old_cycles), posted_noncutting(after)),
    ]


def gate_misses(row):
    misses = row["legacy_gate_misses"] + row["after"].get("orderliness", {}).get("gate_misses", [])
    before, after = row["before"].get("posted"), row["after"].get("posted")
    if before and after and noncutting(after["cycle"]) > noncutting(before["cycle"]) + 1e-8:
        misses = [*misses, "posted non-cutting time"]
    return ", ".join(dict.fromkeys(misses)) or "—"


def operation_misses(total, replay, replay_failures):
    before = total["before"]
    after = total["after"]
    misses = []
    if not before.get("posted") or not after.get("posted") or replay is None:
        misses.append("posted replay unavailable")
    else:
        if after["posted"]["total_s"] > before["posted"]["total_s"]:
            misses.append("posted cycle")
        if noncutting(after["posted"]["cycle"]) > noncutting(before["posted"]["cycle"]) + 1e-8:
            misses.append("posted non-cutting time")
        strict = replay.get("swept_link_certificate_required", False)
        quality = replay["cutting_quality"]
        if not replay["direction_gate"]["pass"] or (strict and quality["wrong_direction_mm"] != 0):
            misses.append("posted direction")
        if not replay["link_gate"]["pass"] or (strict and (quality["engaged_link_mm"] != 0 or quality["engaged_link_moves"] != 0)):
            misses.append("posted fed-link contact")
        if strict and replay.get("entry_violations") != 0:
            misses.append("posted entry violations")
        if replay_failures or any(replay.get("omitted_cut_chords", [])) or any(replay.get("omitted_entry_chords", [])):
            misses.append("native replay assertions")
    if after["plan_wall_ms"] > before["plan_wall_ms"]:
        misses.append("slower than same-run kernel")
    if after["reachable_residue_mm2"] > before["reachable_residue_mm2"]:
        misses.append("reachable residue")
    if after["in_cut_reversals"]:
        misses.append("reversals")
    if after["cut_crossings"]:
        misses.append("loaded crossings")
    return ", ".join(misses) or "—"


def work_row(candidate, sample, indexes, label=None):
    files = [candidate / sample / f"level-{idx}-after.json" for idx in indexes]
    if not all(path.is_file() for path in files):
        return None
    artifacts = [read(path) for path in files]
    stage = lambda key: sum(artifact.get("stage_ms", {}).get(key, 0.0) for artifact in artifacts)
    counter = lambda key: sum(artifact.get("counters", {}).get(key, 0) for artifact in artifacts)
    solved = [attempt for artifact in artifacts for attempt in artifact.get("solved_attempts", [])]
    links = lambda key: sum((artifact.get("link_checks") or {}).get(key, 0.0) for artifact in artifacts)
    return [
        label or sample.title(), fmt(stage("tracing"), 2), fmt(stage("fields"), 2),
        fmt(stage("checks"), 2), fmt(stage("engagement_replay"), 2), fmt(links("wall_ms"), 2),
        counter("candidate_trials"), counter("chord_checks"),
        sum(attempt.get("exact_front_trials", 0) for attempt in solved),
        sum(attempt.get("complete", False) for attempt in solved), len(solved),
        fmt(links("omitted_cut_chords"), 0), fmt(links("omitted_cut_mm"), 2), fmt(links("omitted_entry_chords"), 0),
    ]


WORK_HEADINGS = [
    "Trace ms", "Field ms", "Check ms", "Engagement replay ms", "Final link checks ms",
    "Candidate trials", "Chord checks", "Exact front trials", "Field reported complete",
    "All solved attempts", "Omitted cut chords", "Omitted cut mm", "Omitted entry chords",
]


def prototype_details(candidate, sample, index):
    print(f"## {sample.title()} L{index}")
    print()
    artifact = read(candidate / sample / f"level-{index}-after.json")
    evidence = read(candidate / sample / "prototype-evidence.json")
    if evidence["level"] != index:
        raise ValueError(f"prototype evidence level mismatch for {sample}")
    work = work_row(candidate, sample, [index], f"{sample.title()} L{index}")
    print_table(["Level", *WORK_HEADINGS], [work])
    links = artifact.get("link_checks") or {}
    if links:
        print(
            f"The chronological certifier recorded {len(links['blocked_arrivals'])} blocked arrivals "
            f"and rejected {links['rejected_cut_chords']} cut chords during cut replay. "
            f"The planner recorded {artifact['finish_stretch_mm']:.3f} mm of finishing allowance."
        )
        print()
    attempts = artifact.get("solved_attempts", [])
    if attempts:
        print_table(
            ["Region", "Open", "Last u", "Accepted chains", "Wall branches", "Complete"],
            (
                [row["region"], row["open"], fmt(row["phase"], 6), row["accepted_front_chains"],
                 row["wall_branches"], row["complete"]]
                for row in attempts
            ),
        )
    if evidence["funnels"]:
        print("### Funnel residue")
        print()
        print(
            "Reachable residue is the independent R/64 raster clipped to the same two "
            "chart-coordinate windows for both paths. The west edge is one cutter radius "
            "west of the boss's east pole and the east edge is the block's west face. The "
            "north and south limits are the ends of that straight face. The neck station "
            "splits the windows."
        )
        print()
        print_table(
            ["Funnel", "X range mm", "Y range mm", "Kernel mm²", "Run 14c mm²", "Gate"],
            (
                [row["side"].title(), f"{lo[0]:.3f}–{hi[0]:.3f}", f"{lo[1]:.3f}–{hi[1]:.3f}",
                 f"{row['kernel_reachable_mm2']:.3f}", f"{row['candidate_reachable_mm2']:.3f}",
                 "Pass" if row["candidate_reachable_mm2"] <= row["kernel_reachable_mm2"] + 1e-8 else "Fail"]
                for row in evidence["funnels"] for lo, hi in [row["window_mm"]]
            ),
        )
    bridge_path = candidate / sample / "bridge-reach.json"
    if sample == "manifold" and bridge_path.is_file():
        print("### Bridge clearance")
        print()
        bridges = read(bridge_path)["bridges"]
        rows = [
            (row["name"].title(), row["kernel_cleared_mm2"],
             row["spike_residue_mm2"] - row["candidate_common_residue_mm2"])
            for row in bridges
        ]
        rows.append(("Total", sum(row[1] for row in rows), sum(row[2] for row in rows)))
        print_table(
            ["Bridge", "Kernel cleared mm²", "Run 14c cleared mm²", "Gate"],
            [[name, fmt(kernel, 3), fmt(current, 3),
              "Pass" if current + 1e-8 >= kernel else "Fail"] for name, kernel, current in rows],
        )
        print("The readback uses the same bridge patches as run 14a. [Bridge evidence](manifold/bridge-reach.json)")
        print()
    print("### Air fraction by emitted pass")
    print()
    passes = evidence["air_passes"]
    majority = sum(row["below_half_aim_fraction"] > 0.5 for row in passes)
    print(
        f"The independent engagement replay samples emitted cutting at R/64. The cutoff is "
        f"{0.5 * evidence['aim_deg']:.3f}°. {majority} of {len(passes)} emitted passes have "
        "more than half their cut length below this angle. Chord indices are inclusive "
        "destination indices. The table scores cutting chords."
    )
    print()
    print_table(
        ["Pass", "Emitted chords", "Family", "Cut mm", "Below half aim mm", "Below half aim %"],
        (
            [number, f"{row['first_chord']}–{row['last_chord']}", row["family"].replace("_", " "),
             fmt(row["cut_mm"], 3), fmt(row["below_half_aim_mm"], 3),
             fmt(100.0 * row["below_half_aim_fraction"], 1)]
            for number, row in enumerate(passes, start=1)
        ),
    )
    print(f"[Before and after]({sample}/{sample}-level-{index}-before-after.png) · "
          f"[Machinist view]({sample}/machinist-level-{index}.png)")
    print()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--first-levels", action="store_true")
    parser.add_argument("--view-index", action="store_true", help="Add the 37 paired and machinist image links after verifying they exist")
    args = parser.parse_args()
    samples = PROTOTYPES if args.first_levels else SAMPLES
    history = historical_rows()
    results = {}
    for sample in samples:
        candidate_sample = args.candidate / sample
        new = read(candidate_sample / "metrics.json")
        if not args.first_levels:
            expected = set(range(SAMPLES[sample]))
            assert set(levels(new)) == expected, (sample, set(levels(new)), expected)
        historical_replays = [
            read(HISTORY / run / sample / "after-camcheck.json")
            for run in ("run13b", "run14a")
        ]
        replay_path = candidate_sample / "after-camcheck.json"
        replay = read(replay_path) if replay_path.is_file() else None
        gate_path = candidate_sample / "camcheck-gates.txt"
        replay_failures = gate_path.read_text().splitlines() if gate_path.is_file() else []
        results[sample] = (new, historical_replays, replay, replay_failures)
    headings = [*METRICS, "Non-cutting s"]
    if args.first_levels:
        print("# Run 14c first levels")
        print()
        rows = []
        for sample, idx in PROTOTYPES.items():
            new, historical_replays, *_ = results[sample]
            row = levels(new)[idx]
            reference = history[f"{sample.title()} per-level metrics", f"L{idx}"]
            rows.append([f"{sample.title()} L{idx}", *fields(row, reference, historical_replays, idx)])
        print_table(["Level", *headings], rows)
        print(REFERENCES)
        print()
        print("The production replay measures each sample path in chronological order. The table reports the two prototype levels.")
        print()
        for sample, idx in PROTOTYPES.items():
            new, *_ = results[sample]
            print(f"- {sample.title()} L{idx} misses {gate_misses(levels(new)[idx])}.")
        print()
        for sample, idx in PROTOTYPES.items():
            prototype_details(args.candidate, sample, idx)
        return
    print("# S5 round 4 run 14c")
    print()
    print("## Posted operation totals")
    print()
    rows = []
    for sample, (new, historical_replays, replay, replay_failures) in results.items():
        total = new["totals"]
        reference = history["Posted operation totals", sample.title()]
        ratio = total["after"]["plan_wall_ms"] / total["before"]["plan_wall_ms"]
        rows.append([
            sample.title(), *fields(total, reference, historical_replays),
            f"{ratio:.2f}×", operation_misses(total, replay, replay_failures),
        ])
    print_table(["Sample", *headings, "Spike/kernel", "Run 14c misses"], rows)
    print(REFERENCES)
    print()
    work_rows = [row for sample, (new, *_) in results.items() if (row := work_row(args.candidate, sample, levels(new))) is not None]
    if work_rows:
        print("## Planning work")
        print()
        print_table(["Sample", *WORK_HEADINGS], work_rows)
    for sample, (new, historical_replays, *_) in results.items():
        print(f"## {sample.title()} per-level metrics")
        print()
        rows = []
        for idx, row in levels(new).items():
            reference = history[f"{sample.title()} per-level metrics", f"L{idx}"]
            rows.append([f"L{idx}", *fields(row, reference, historical_replays, idx), gate_misses(row)])
        print_table(["Level", *headings, "Run 14c misses"], rows)
    if any(failures for *_, failures in results.values()):
        print("## Native production replay assertion failures")
        print()
        for sample, (*_, failures) in results.items():
            if not failures:
                continue
            print(f"### {sample.title()}")
            print()
            for message in failures:
                print(f"- {message}")
            print()
    retry_rows = []
    for sample, (new, *_) in results.items():
        for idx in levels(new):
            artifact = read(args.candidate / sample / f"level-{idx}-after.json")
            if artifact.get("discarded_plan_ms", 0.0) > 0.0:
                retry_rows.append([sample.title(), f"L{idx}", str(artifact.get("open_floor_stock_admitted", False)).lower(),
                                   fmt(artifact["discarded_plan_ms"], 2)])
    if retry_rows:
        print("## Open-floor arrival retries")
        print()
        print_table(["Sample", "Level", "Wider mask selected", "Discarded plan ms"], retry_rows)
    if args.view_index:
        print("## Machinist views")
        print()
        for sample, (new, *_) in results.items():
            print(f"### {sample.title()}")
            print()
            for idx in levels(new):
                pair = f"{sample}/{sample}-level-{idx}-before-after.png"
                machinist = f"{sample}/machinist-level-{idx}.png"
                for image in (pair, machinist):
                    assert (args.candidate / image).stat().st_size > 0
                print(f"- L{idx} [before and after]({pair}), [machinist view]({machinist})")
            print()


if __name__ == "__main__":
    main()
