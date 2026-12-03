#!/usr/bin/env python3
"""Generate the S5 comparison report from the per-level replay results."""

import argparse
import json
from collections import Counter
from pathlib import Path


PROBES = (("manifold", 5), ("mold", 11), ("bracket", 4))


def read(path):
    return json.loads(path.read_text())


def number(value, digits=0):
    return "—" if value is None else f"{value:.{digits}f}"


def percent(value):
    return "—" if value is None else f"{value:.2%}"


def pair(item, cell):
    return " → ".join(cell(item[side]) for side in ("before", "run9", "after"))


def table(headings, rows):
    def line(cells):
        return "| " + " | ".join(map(str, cells)) + " |"

    return [line(headings), line(["---:"] + ["---"] * (len(headings) - 1)),
            *(line(row) for row in rows), ""]


def amount(measure, key):
    events = measure[key]
    excepted = sum(event["exception"] is not None for event in events)
    return str(len(events)) + (f" ({excepted} recorded)" if excepted else "")


def residue(metrics):
    return "/".join(number(metrics[key], 2) for key in (
        "reachable_residue_mm2", "enclosed_reachable_residue_mm2", "total_residue_mm2",
    ))


def legacy_table(levels, totals):
    columns = [
        ("Reversals", lambda m: number(m["in_cut_reversals"])),
        ("Short passes", lambda m: number(m["short_passes"])),
        ("Cycle s", lambda m: number(m["est_cycle_s"], 2)),
        ("Reachable / enclosed / total residue mm²", residue),
        ("Lateral p95 / peak °", lambda m: "/".join(number(m[k], 1) for k in ("engagement_p95_deg", "engagement_max_deg"))),
        ("Plan ms", lambda m: number(m["plan_wall_ms"], 2)
         if (totals and m is totals["before"]) or m["plan_wall_ms_scope"] != "operation" else "—"),
        ("Lifts", lambda m: number(m["lifts"])),
        ("Finishing", lambda m: percent(m["finish_stretch_fraction"])),
    ]
    rows = [*levels, {"level": "**Total**", **totals}] if totals else levels
    return table(
        ["Level", *(label for label, _ in columns)],
        ([item["level"], *(pair(item, cell) for _, cell in columns)]
         for item in rows),
    )


def parallelism(measure):
    directed = number(measure["neighbour_p95_deg"], 1)
    axial = number(measure["neighbour_p95_mod_180_deg"], 1)
    return f"{directed}/{axial}"


def ordering(measure):
    adjacent = measure["adjacent_pairs"]
    total = measure["consecutive_pairs"]
    fraction = percent(measure["monotonicity"])
    switches = amount(measure, "early_region_switches")
    return f"{adjacent}/{total} ({fraction}), {switches} early"


def pattern(measure):
    regions = len(measure["regions"])
    count = measure["pattern_count"]
    untagged = measure["untagged_passes"]
    if untagged and all(item["inferred_family"] for item in measure["passes"]):
        return f"{count}/{regions} inferred"
    return f"{count}/{regions}" + (f", {untagged} untagged" if untagged else "")


def leads(measure):
    tangent = amount(measure, "non_tangent_leads")
    radius = amount(measure, "inconsistent_leads")
    return f'{tangent}/{radius}/{measure["lead_count"]}'


def smoothness(measure):
    heading_rate = number(measure["smoothness_p99_deg_per_mm"], 1)
    return f'{heading_rate}/{amount(measure, "heading_jumps")}'


def order_table(levels):
    columns = [
        ("Neighbour p95 directed/axial °", parallelism),
        ("Worst spacing CV", lambda o: number(o["worst_spacing_cv"], 3)),
        ("Adjacent pairs, early switches", ordering),
        ("Patterns/regions", pattern),
        ("Non-tangent/radius/total leads", leads),
        ("Smoothness °/mm, jumps", smoothness),
        ("Cut crossings loaded/geometric",
         lambda o: f'{o["cut_crossings"]}/{number(o.get("geometric_cut_crossings"))}'),
    ]
    return table(
        ["Level", *(label for label, _ in columns)],
        ([item["level"], *(pair(item, lambda m: cell(m["orderliness"])) for _, cell in columns)]
         for item in levels),
    )


def stub_table(levels):
    def tiny(measure):
        return f'{amount(measure, "tiny_moves")}/{number(measure["tiny_moves_mm"], 2)}'

    def air(measure):
        return f'{len(measure["fed_air"])}/{number(measure["fed_air_mm"], 2)}/{percent(measure["fed_air_share"])}'

    columns = [
        ("Tiny moves / mm", tiny),
        ("Short family passes", lambda o: amount(o, "short_family_passes")),
        ("Fed-air stretches / mm / share", air),
        ("Fed length below 5°", lambda o: percent(o["below_5_deg_share"])),
    ]
    return table(
        ["Level", *(label for label, _ in columns)],
        ([item["level"], *(pair(item, lambda m: cell(m["orderliness"])) for _, cell in columns)]
         for item in levels),
    )


def location(at):
    return f"({at[0]:.2f}, {at[1]:.2f})"


def top_offenders(levels):
    def rank(record, longest_first):
        level, event, _ = record
        length = event["length_mm"]
        return (-length if longest_first else length, level, event["first_chord"])

    for side, planner in [("before", "Kernel"), ("run9", "Run 9"), ("after", "Run 11")]:
        for metric, label, longest_first in [
            ("tiny_moves", "Tiny move", False),
            ("short_family_passes", "Short family pass", False),
            ("fed_air", "Fed-air stretch", True),
        ]:
            records = [
                (item["level"], event, item[side]["orderliness"]["exceptions"])
                for item in levels for event in item[side]["orderliness"][metric]
            ]
            records.sort(key=lambda record: rank(record, longest_first))
            for level, event, exceptions in records[:5]:
                exception = event["exception"]
                reason = "—" if exception is None else exceptions[exception]["reason"].replace("|", r"\|")
                length = event["length_mm"]
                yield [level, planner, label, number(length, 4 if length < 0.1 else 2), location(event["at"]),
                       f'{event["first_chord"]}–{event["last_chord"]}', reason]


def verification_misses(metrics):
    misses = []
    for name, value in metrics["verification"].items():
        if name.startswith("first_"):
            continue
        passed = value is True if name == "finish_budget_ok" else value == 0
        if not passed:
            misses.append(f"{name.replace('_', ' ')} ({value})")
    if metrics["gouge_samples"]:
        misses.append(f'gouge samples ({metrics["gouge_samples"]})')
    return misses


def verification_status(metrics):
    if "verification" not in metrics:
        return "—"
    misses = verification_misses(metrics)
    return failures(misses) if misses else "Pass"


def failures(misses):
    return ", ".join(misses) if misses else "—"


def level_status(heading, levels):
    if not levels:
        return f"{heading} passed on every level."
    return f"{heading} missed on {', '.join(f'L{i}' for i in levels)}."


def gate_sequence(*measurements):
    return " → ".join(failures(misses) if misses is not None else "—" for misses in measurements)


def validate_baseline(item, previous, sample):
    section_keys = ("top", "depth", "local_refinement")
    baseline_keys = (
        "cut_mm", "aim_deg", "in_cut_reversals", "short_passes", "est_cycle_s",
        "reachable_residue_mm2", "enclosed_reachable_residue_mm2", "total_residue_mm2",
    )
    if any(item[key] != previous[key] for key in section_keys) or any(
        item["before"][key] != previous["before"][key] for key in baseline_keys
    ):
        raise ValueError(f'{sample} L{item["level"]} differs from the run 9 baseline')


def probe_metrics(path, sample, level):
    report = read(path)
    if report["sample"] != sample:
        raise ValueError(f'{path} identified {report["sample"]} instead of {sample}')
    return next(item for item in report["levels"] if item["level"] == level)


def probe_gates(include_mold_lifts):
    legacy = [
        ("reversals", "Reversals", lambda m: str(m["in_cut_reversals"])),
        ("short passes", "Legacy short passes", lambda m: str(m["short_passes"])),
        ("cycle", "Estimated cycle s", lambda m: number(m["est_cycle_s"], 2)),
        ("reachable residue", "Reachable residue mm²", lambda m: number(m["reachable_residue_mm2"], 2)),
        ("pocket residue", "Enclosed reachable residue mm²", lambda m: number(m["enclosed_reachable_residue_mm2"], 2)),
        ("total residue", "Total residue mm²", lambda m: number(m["total_residue_mm2"], 2)),
        ("lateral p95", "Lateral p95 °", lambda m: number(m["engagement_p95_deg"], 1)),
        ("plan time", "Plan ms", lambda m: number(m["plan_wall_ms"], 2)
         if m["plan_wall_ms_scope"] == "level" else "—"),
        ("release, one thread", "Release and one thread", lambda m: f'{m["plan_profile"]}, {m["plan_threads"]}'
         if "plan_profile" in m else "—"),
        ("independent replay", "Independent chord verification", verification_status),
    ]
    if include_mold_lifts:
        legacy.append(("Mold lifts", "Lifts", lambda m: str(m["lifts"])))
    order = [
        ("pattern count", "Families/regions", pattern),
        ("neighbour parallelism", "Neighbour p95 directed/axial °", parallelism),
        ("spacing uniformity", "Worst spacing CV", lambda o: number(o["worst_spacing_cv"], 3)),
        ("order monotonicity", "Adjacent pairs", lambda o: percent(o["monotonicity"])),
        ("early region switches", "Early region switches", lambda o: amount(o, "early_region_switches")),
        ("untagged passes", "Untagged passes", lambda o: str(o["untagged_passes"])),
        ("non-tangent leads", "Non-tangent leads", lambda o: amount(o, "non_tangent_leads")),
        ("inconsistent lead radius", "Inconsistent lead radii", lambda o: amount(o, "inconsistent_leads")),
        ("cut heading jumps", "Cut heading jumps over 30°", lambda o: amount(o, "heading_jumps")),
        ("cut crossings", "Crossings loaded/geometric", lambda o: f'{o["cut_crossings"]}/{o["geometric_cut_crossings"]}'),
        ("tiny moves", "Tiny moves", lambda o: amount(o, "tiny_moves")),
        ("short family passes", "Short family passes", lambda o: amount(o, "short_family_passes")),
        ("fed air", "Fed-air share", lambda o: percent(o["fed_air_share"])),
    ]
    return legacy, order


def probe_score(item, count):
    missed = set(item["legacy_gate_misses"]) | set(item["after"]["orderliness"]["gate_misses"])
    return f"{count - len(missed)}/{count}"


def solved_notices(metrics):
    return Counter(notice["kind"] for notice in metrics.get("fallbacks", ()))


def probe_progress(metrics):
    notices = solved_notices(metrics)
    return "/".join(str(notices[kind]) for kind in (
        "solved_field_rung", "solved_field_wall", "solved_field_saddle",
    ))


def probe_rows(kernel, trials, gates, metrics, misses):
    for key, label, measure in gates:
        cells = [label, measure(metrics(kernel))]
        for trial in trials:
            value = measure(metrics(trial["after"]))
            result = "fail" if key in misses(trial) else "pass"
            cells.append(f"{value} ({result})")
        yield cells


def probe_report(run, previous):
    tables = []
    scores = []
    for sample, level in PROBES:
        name = f"{sample.capitalize()} L{level}"
        old = probe_metrics(previous / sample / "metrics.json", sample, level)
        probe_dirs = [Path("probes") / f"{sample}-l{level}-{mode}" for mode in ("harmonic", "poisson")]
        trial_paths = [path / "metrics.json" for path in probe_dirs]
        trials = [old, *(probe_metrics(run / path, sample, level) for path in trial_paths)]
        for trial in trials[1:]:
            validate_baseline(trial, old, sample)
        kernel = trials[1]["before"]
        legacy, order = probe_gates(sample == "mold")
        scores.append([name, *(probe_score(trial, len(legacy) + len(order)) for trial in trials)])
        aim = number(kernel["aim_deg"], 2)
        tables.extend([
            f"### {name}", "",
            f"Lateral aim {aim}°. Lead and motion counts show recorded exceptions in parentheses.",
            " ".join(f"[{label} replay metrics]({path.as_posix()})."
                     for label, path in zip(("Laplace", "Poisson"), trial_paths)), "",
            *table(["Gate", "Kernel reference", "Run 9", "Laplace", "Poisson"], [
                *probe_rows(kernel, trials, legacy, lambda m: m, lambda item: item["legacy_gate_misses"]),
                *probe_rows(kernel, trials, order, lambda m: m["orderliness"],
                            lambda item: item["after"]["orderliness"]["gate_misses"]),
                ["Recorded finishing length share", *(percent(m["finish_stretch_fraction"])
                  for m in [kernel, *(trial["after"] for trial in trials)])],
                ["Lateral cut below half aim", *(percent(m["under_half_aim_fraction"])
                  for m in [kernel, *(trial["after"] for trial in trials)])],
                ["Wall contour mm", *(number(m["wall_contour_mm"], 2)
                  for m in [kernel, *(trial["after"] for trial in trials)])],
                ["Solved rungs / final wall rungs / saddle detections", "—",
                 *(probe_progress(trial["after"]) for trial in trials)],
            ]),
        ])
    return [
        "## Probe comparison", "",
        "Pass counts use the existing comparison gates. The same release, single-thread kernel section "
        "provides the reference for each mode. The replay metrics also count fallback motion.", "",
        *table(["Probe", "Run 9 passed", "Laplace passed", "Poisson passed"], scores),
        *tables,
    ]


def planner_details(sample_dir, previous_dir, levels):
    notes = []
    work = []
    for item in levels:
        level = item["level"]
        plan_name = f"level-{level}-after.json"
        plan = read(sample_dir / plan_name)
        old_plan = read(previous_dir / plan_name)
        plans = (old_plan, plan)
        count = lambda key: " → ".join(number(p["counters"].get(key)) for p in plans)
        duration = lambda key: " → ".join(number(p["stage_ms"].get(key), 2) for p in plans)
        work.append([
            level, *(count(key) for key in ("contour_traces", "candidate_trials", "chord_checks")),
            *(duration(stage) for stage in ("fields", "tracing", "checks", "links")),
        ])
        reachable = [gap for gap in plan["gaps"] if gap["kind"] == "uncut_stock"]
        largest = max(reachable, key=lambda gap: gap["area_mm2"], default=None)
        if largest is not None:
            notes.append(
                f'- L{level} leaves {len(reachable)} reachable planner patches. The largest is '
                f'{largest["area_mm2"]:.2f} mm² near {location(largest["location"])}. '
                f'{largest["reason"].rstrip(".")}.'
            )
        notices = Counter(
            (notice["kind"], notice["reason"]) for notice in plan.get("fallbacks", [])
            if notice["kind"] not in {"contour_air_link", "contour_air_lift"}
        )
        for (kind, reason), count in sorted(notices.items()):
            if not kind.startswith(("field_", "solved_field_", "channel_trochoid")) and not any(
                word in kind for word in ("fallback", "blocked", "fillet", "stopped")
            ):
                continue
            notes.append(f'- L{level} recorded {count} × {kind.replace("_", " ")}. {reason.rstrip(".")}.')
        checks = plan.get("pocket_checks", [])
        if checks:
            notes.append(f'- L{level} checked {len(checks)} terminal pocket tips.')
            for check in checks:
                rejection = check["last_rejection"]
                why = (f'{rejection["check"].replace("_", " ")} at {location(rejection["at"])} '
                       f'({rejection["measured"]:.3f} against {rejection["limit"]:.3f})'
                       if rejection else "no rejected chord recorded")
                notes.append(
                    f'  - Near {location(check["tip"])}. {check["reachable_samples"]} '
                    f'reachable planning samples remain in the tip disc, {why}.'
                )
    return notes, work


def sample_report(sample_dir, previous_dir):
    report = read(sample_dir / "metrics.json")
    levels, totals = report["levels"], report["totals"]
    sample = report["sample"]
    previous = read(previous_dir / sample / "metrics.json")
    previous_levels = {item["level"]: item for item in previous["levels"]}
    for item in levels:
        old = previous_levels[item["level"]]
        validate_baseline(item, old, sample)
        item["run9"] = old["after"]
    same_levels = set(previous_levels) == {item["level"] for item in levels}
    if same_levels:
        totals["run9"] = previous["totals"]["after"]
    first = levels[0]["after"]
    aims = ", ".join(f"{aim:.2f}°" for aim in sorted({round(item["before"]["aim_deg"], 2) for item in levels}))
    legacy = [item["level"] for item in levels if item["legacy_gate_misses"]]
    order = [item["level"] for item in levels if item["after"]["orderliness"]["gate_misses"]]
    verification = [item["level"] for item in levels if verification_misses(item["after"])]
    scoped = ", ".join(f'L{item["level"]}' for item in levels if item.get("local_refinement"))
    images = [f"[L{level['level']}]({sample}/machinist-level-{level['level']}.png)" for level in levels]
    pairs = [f'[L{level} before and after]({sample}/{sample}-level-{level}-before-after.png)'
             for level in report["image_levels"]]
    patterns = Counter(family for item in levels
                       for region in item["after"]["orderliness"]["regions"]
                       for family in region["families"])
    family_names = {"spiral_to_offset": "spiral→offset"}
    families = ", ".join(f"{family_names.get(family, family.replace('_', ' '))} ({count})"
                         for family, count in sorted(patterns.items())) or "—"
    notices = sum((solved_notices(item["after"]) for item in levels), Counter())
    lines = [
        f"## {sample.capitalize()}", "",
        *([f'Estimated cycle {pair(totals, lambda m: number(m["est_cycle_s"], 2))} s. Lateral aim {aims}.']
          if same_levels else [f'Lateral aim {aims}.']),
        f'The kernel used {report.get("kernel_profile", "unknown")} with {report.get("kernel_threads", "unknown")} thread. '
        f'The spike used {first.get("plan_profile", "unknown")} with {first.get("plan_threads", "unknown")} thread.',
        " ".join([level_status("Legacy gates", legacy), level_status("Orderliness and tiny-motion gates", order),
                  level_status("Independent verification", verification)]),
        f'Run 11 recorded {notices["solved_field_rung"]} solved interior rungs, '
        f'{notices["solved_field_wall"]} solved final wall rungs and {notices["solved_field_saddle"]} saddle detections.',
        f'Run 11 family occurrences across the level regions are {families}.',
        *([f"Refinement scope applies on {scoped}."] if scoped else []), "",
        "Machinist views " + " · ".join(images) + ".", "",
        ", ".join([*pairs, f"[Full metrics]({sample}/metrics.json)"]) + ".", "",
        "### Legacy gates", "",
        "Each level requires zero reversals, at least 50% fewer legacy short passes, at least 20% lower "
        "estimated cycle time, no higher residue or planning time, lateral engagement p95 within 5° of aim, "
        "and a passing independent replay. Mold additionally requires at most the kernel lift count. "
        "Timing uses release builds with one thread.", "",
        *legacy_table(levels, totals if same_levels else None),
        "### Orderliness", "",
        "Directed headings use the full circle. Axial headings fold into 180°. The spacing column is the "
        "worst regional coefficient of variation. Per-region values and comparison sample counts are in "
        "the full metrics. Adjacent pairs use a 1.5-stepover radius. Pattern counts sum distinct families "
        "within each region. Lead columns show the non-tangent, inconsistent-radius, and inspected totals. "
        "A heading jump above 15° fails lead tangency. Smoothness shows p99 heading change per mm followed "
        "by the count of cutting jumps over 30°. "
        "The gates allow directed p95 up to 10° and spacing CV up to 0.15. They require at least 90% adjacent "
        "pairs, one unexcepted family per region, zero run-6-style loaded cut crossings, and zero unexcepted "
        "early switches, lead violations, or cutting jumps. The supplemental geometric crossing count checks "
        "every cut-tagged chord across different passes, including chords in air.", "",
        *order_table(levels),
        "### Tiny moves, short family passes, and fed air", "",
        "Tiny moves measure uninterrupted feed stretches under three tool diameters. Tangent leads join their "
        "cut stretches. Short family passes are below 25% of their region's median cutting length. The reported "
        "fed-air share sums entire feed stretches whose length is more than half below 5°. The final column "
        "gives the share of all fed length measured below 5°. The gates require zero unexcepted tiny moves and "
        "short family passes and less than 5% fed air.", "",
        *stub_table(levels),
        "### Gate misses by level", "",
        "Legacy lists show run 9 → run 11 against the kernel reference. Orderliness and tiny-motion "
        "lists show kernel → run 9 → run 11. Independent verification shows run 9 → run 11.", "",
        *table(["Level", "Legacy", "Orderliness and tiny-motion", "Independent verification"], (
            [item["level"],
             gate_sequence(previous_levels[item["level"]]["legacy_gate_misses"], item["legacy_gate_misses"]),
             gate_sequence(*(item[side]["orderliness"]["gate_misses"] for side in ("before", "run9", "after"))),
             " → ".join(verification_status(item[side]) for side in ("run9", "after"))]
            for item in levels
        )),
    ]
    offenders = list(top_offenders(levels))
    if offenders:
        lines.extend([
            "### Largest fed-air and shortest feed offenders", "",
            "Up to five entries per planner and diagnostic. Coordinates are in chart millimetres. "
            "Chord numbers index the destination point in the original path.", "",
            *table(["Level", "Planner", "Diagnostic", "Length mm", "Chart coordinates", "Chords", "Recorded reason"],
                   offenders),
        ])
    planner, work = planner_details(sample_dir, previous_dir / sample, levels)
    lines.extend([
        "### Planner work, run 9 → run 11", "",
        "Stage times are wall-clock measurements. Counters describe deterministic work.", "",
        *table(["Level", "Traces", "Candidate trials", "Chord checks",
                "Fields ms", "Tracing ms", "Checks ms", "Links ms"], work),
    ])
    if planner:
        lines.extend(["### Reachable stock and terminal checks", "", *planner, ""])
    return lines


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path)
    parser.add_argument("samples", nargs="*")
    parser.add_argument("--previous", type=Path, default=Path(__file__).resolve().parents[1] / "run9")
    parser.add_argument("--notes", action="append", type=Path, default=[],
                        help="Markdown for the diagnosis, implementation findings or visual review")
    parser.add_argument("--probes", action="store_true", help="Include Laplace and Poisson probe tables")
    parser.add_argument("--link-manifest", type=Path,
                        help="Manifest of frozen posted timing traces for the link breakdown")
    options = parser.parse_args()
    link_manifest = options.link_manifest or options.run / "link-manifest.json"
    if not options.samples and not options.probes and not link_manifest.is_file():
        parser.error("specify sample directories, --probes or --link-manifest")
    lines = [
        "# S5 run 11 comparison", "",
        "Level tables show kernel → run 9 → run 11 in the same dumped sections. "
        "Reachable residue and load are from independent replay. Timings compare the isolated level plans. "
        "Kernel total planning time measures the shared full operation and spike total sums separate levels. "
        "An em dash marks an unavailable observation or an empty gate-miss list.", "",
    ] if options.samples or options.probes else []
    for notes in options.notes:
        body = notes.read_text().strip()
        if body.startswith("# "):
            body = "#" + body
        lines.extend([body, ""])
    if options.probes:
        lines.extend(probe_report(options.run, options.previous))
    for sample in options.samples:
        lines.extend(sample_report(options.run / sample, options.previous))
    if options.link_manifest or link_manifest.is_file():
        from link_report import markdown, summarize

        links = summarize(link_manifest)
        if options.samples:
            links = {sample: links[sample] for sample in options.samples}
        lines.extend(markdown(links))
    print("\n".join(lines))


if __name__ == "__main__":
    main()
