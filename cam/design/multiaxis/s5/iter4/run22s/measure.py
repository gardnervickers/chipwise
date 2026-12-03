#!/usr/bin/env python3
"""Run the coverage gate and collect independent replay receipts."""

import argparse
from collections import Counter
from dataclasses import dataclass
import csv
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[5]
COUPONS = ("a-straight-band", "b-convex-band", "n-short-side-band", "l-asymmetric-skin")
VARIANTS = ("base", "rotate", "shift", "mirror", "double", "wall-plus", "wall-minus", "dump")
SAMPLES = (("bracket", 3), ("bracket", 5), ("mold", 11))
ENV = {k: v for k, v in os.environ.items() if not k.startswith(("S5_", "CHIPWISE_CAM_TIMINGS"))}
ENV.update(RAYON_NUM_THREADS="4", RUST_TEST_THREADS="8", CARGO_BUILD_JOBS="8")
CUT = {"Cut", "WallContour"}
MIN_COVERAGE_RATIO = 0.98


@dataclass(frozen=True)
class Case:
    family: str
    variant: str
    level: int
    sample: str | None = None

    @property
    def key(self):
        return self.family if self.sample else f"{self.family}/{self.variant}"

    @property
    def archive_key(self):
        return self.sample or "coupons/" + self.key

    @property
    def dump_file(self):
        return f"level-{self.level}.json"

    @property
    def path_file(self):
        return f"level-{self.level}-after.json"


def cases(stage):
    selected = {"coupons": range(4), "gate": range(4), "remaining": (), "all": range(4)}[stage]
    for index in selected:
        for variant in VARIANTS:
            yield Case(COUPONS[index], variant, 0)
    selected = {"coupons": (), "gate": SAMPLES[:1], "remaining": SAMPLES[1:], "all": SAMPLES}[stage]
    for sample, level in selected:
        yield Case(f"{sample}-l{level}", "base", level, sample)


def read(path):
    return json.loads(path.read_text())


def write(path, value):
    path.write_text(json.dumps(value, separators=(",", ":")) + "\n")


def link(source, destination):
    if destination.is_symlink():
        destination.unlink()
    destination.symlink_to(source.resolve(strict=True))


def command(args, log, overrides=None, tolerate=False, timeout=300):
    with log.open("wb") as stream:
        result = subprocess.run(args, env=ENV | (overrides or {}), cwd=ROOT, stdout=stream,
                                stderr=subprocess.STDOUT, timeout=timeout)
    if result.returncode and not tolerate:
        raise RuntimeError(f"command failed ({result.returncode}), see {log}")
    return result.returncode


def case_inputs(args, case):
    return args.scratch / "inputs" / case.key


def prepare(args, case):
    out = case_inputs(args, case)
    out.mkdir(parents=True, exist_ok=True)
    if case.sample:
        frozen = ROOT / "target/s5" / case.sample
        for index in range(case.level + 1):
            name = f"level-{index}.json"
            link(frozen / name, out / name)
        link(frozen / "summary.json", out / "summary.json")
    else:
        name = case.family
        frozen = (args.coupon_archive / "final-inputs" / name if case.variant == "base" else
                  args.coupon_archive / "final-twins" / name / case.variant)
        link(frozen / case.dump_file, out / case.dump_file)


def plan(args, case, mode):
    for repeat in range(1, 4):
        output = args.scratch / mode / case.key / str(repeat)
        output.mkdir(parents=True, exist_ok=True)
        plan_file = output / case.path_file
        if plan_file.is_file() and (output / "wall-s").is_file():
            continue
        if mode == "current":
            archive = args.baseline_archive / f"run-{repeat}" / case.archive_key
            if (archive / case.path_file).is_file():
                link(archive / case.path_file, plan_file)
                if (archive / "wall-s").is_file():
                    link(archive / "wall-s", output / "wall-s")
                    continue
        overrides = {}
        if case.sample:
            overrides["S5_POST_MODEL"] = str(ROOT / "target/s5" / case.sample / "posted-model.json")
        if mode == "stepper":
            overrides["S5_STEPPER"] = "1"
        binary = args.stepper if mode == "stepper" else args.baseline
        started = time.monotonic()
        command([binary, "plan", case_inputs(args, case), output, "--fronts", "wavefront"],
                output / "plan.log", overrides)
        elapsed = time.monotonic() - started
        if not plan_file.is_file():
            raise RuntimeError(f"no plan for {case.key}: {output / 'plan.log'}")
        (output / "wall-s").write_text(f"{elapsed:.6f}\n")
        print(f"{mode} {case.key} run {repeat} wall {elapsed:.3f} s", flush=True)


def kernel_coupon(args, case, out):
    receipts = []
    for repeat in range(1, 4):
        raw = out / f"kernel-{repeat}.json"
        if not raw.is_file() or not raw.stat().st_size:
            log = out / f"kernel-{repeat}.log"
            with raw.open("wb") as stdout, log.open("wb") as stderr:
                result = subprocess.run([args.kernel_coupon, case_inputs(args, case) / case.dump_file],
                                        env=ENV, cwd=ROOT, stdout=stdout, stderr=stderr, timeout=300)
            if result.returncode:
                raw.unlink()
                raise RuntimeError(f"coupon kernel refused {case.key}, see {log}")
        receipts.append(read(raw))
    if any(item["before_path"] != receipts[0]["before_path"] for item in receipts):
        raise RuntimeError(f"nondeterministic coupon kernel geometry: {case.key}")
    return {
        "before_path": receipts[0]["before_path"],
        "kernel_level_ms": min(item["kernel_level_ms"] for item in receipts),
    }


def prepare_replay(args, case):
    out = args.scratch / "replay-input" / case.key
    out.mkdir(parents=True, exist_ok=True)
    source = case_inputs(args, case)
    if case.sample:
        link(source / case.dump_file, out / case.dump_file)
        link(source / "summary.json", out / "summary.json")
    else:
        kernel = kernel_coupon(args, case, out)
        # The two planners see the original synthetic input. Only the
        # evaluator sees the coupon kernel as the before path.
        write(out / case.dump_file, read(source / case.dump_file) | kernel)
    return out


def posted_replay(args, case, output):
    mode = output.parent.name
    archive = args.baseline_archive / "run-1" / case.sample
    candidate = archive if mode == "current" else args.scratch / mode / case.key / "1"
    composite = output / "posted-input"
    composite.mkdir(exist_ok=True)
    for file in archive.glob("level-*-after.json"):
        dest = composite / file.name
        level = int(file.name.split("-")[1])
        if level <= case.level:
            link(candidate / file.name, dest)
        else:
            if dest.is_symlink():
                dest.unlink()
            write(dest, {"after_path": [], "swept_link_certificate_required": True})
    receipt = output / "after-camcheck.json"
    receipt.unlink(missing_ok=True)
    status = command([args.camcheck, "s5_after_camcheck", "--ignored", "--nocapture"],
                     output / "posted.log",
                     {
                         "S5_SAMPLE": case.sample,
                         "S5_AFTER_DIR": str(composite),
                         "S5_AFTER_CAMCHECK": str(receipt),
                     }, tolerate=True)
    (output / "posted-status").write_text(f"{status}\n")
    if not receipt.is_file():
        raise RuntimeError(f"sample posted replay failed, see {output / 'posted.log'}")


def replay(args, case, mode):
    source = prepare_replay(args, case)
    output = args.scratch / "replay" / mode / case.key
    output.mkdir(parents=True, exist_ok=True)
    planned = args.scratch / mode / case.key / "1" / case.path_file
    if mode == "current" and not planned.is_file():
        planned = args.baseline_archive / "run-1" / case.archive_key / case.path_file
    link(planned, output / case.path_file)
    if case.sample:
        posted_replay(args, case, output)
    command([args.stepper, "compare", source, output, "--levels", str(case.level), "--residue-data"],
            output / "compare.log", {"S5_SLIVER_GATES": "1"})
    print(f"{mode} {case.key} replay", flush=True)


def block_seconds(a, b, feeds=(3000.0, 714.0)):
    """Same axis-wise exact-stop timing as the evaluator, for unposted fixtures."""
    travel = [abs(b[k] - a[k]) for k in ("x", "y", "z_chart_depth")]
    length = math.hypot(*travel)
    if length <= 1e-10:
        return 0.0
    cut, entry = feeds
    speed = {"Rapid": math.inf, "Retract": math.inf, "Ramp": entry, "Plunge": entry}
    max_axis = max(travel)
    acceleration = 1000.0 / max_axis
    peak = min(300.0 / max_axis, speed.get(b["kind"], cut) / (60 * length),
               math.sqrt(acceleration))
    return 1.0 / peak + peak / acceleration


def exact_stop(metrics, path):
    if posted := metrics.get("posted"):
        cycle = posted["cycle"]
        return cycle["cutting_s"], cycle["fed_links_s"] + cycle["rapid_s"], "production post"
    if not path:
        return 0.0, 0.0, "coupon block model"
    cut = 0.0
    travel = 0.0
    for a, b in zip(path, path[1:]):
        seconds = block_seconds(a, b)
        if b["kind"] in CUT:
            cut += seconds
        elif b["kind"] not in {"Ramp", "Plunge"}:
            travel += seconds
    return cut, travel, "coupon block model"


def plan_repeats(args, case, mode):
    directories = [args.scratch / mode / case.key / str(i) for i in range(1, 4)]
    runs = [read(out / case.path_file) for out in directories]
    changed = [
        i for i, value in enumerate(runs, 1)
        if any(value.get(k) != runs[0].get(k) for k in ("after_path", "pass_tags", "lead_tags",
                                                      "path_exceptions", "finish_stretches"))
    ]
    if changed:
        raise RuntimeError(f"nondeterministic {mode} {case.key}, repeats {changed}")
    return min(p["plan_wall_ms"] for p in runs) / 1_000, [
        float((out / "wall-s").read_text()) for out in directories
    ]


def summarize_case(args, case, mode):
    output = args.scratch / "replay" / ("current" if mode == "kernel" else mode) / case.key
    snapshot = read(output / "metrics.json")["levels"][0]
    evaluated = snapshot["before" if mode == "kernel" else "after"]
    if "evaluation_gap" in evaluated:
        raise RuntimeError(f"no evaluator receipt for {mode} {case.key}: {evaluated['evaluation_gap']}")
    if mode == "kernel":
        path = read(args.scratch / "replay-input" / case.key / case.dump_file)["before_path"]
        elapsed = evaluated["plan_wall_ms"] / 1_000
        wall = [None] * 3
        selected = {}
        plan_source = "four-worker coupon adapter" if not case.sample else "archived one-worker level"
        if case.sample and args.kernel_reference:
            runs = args.kernel_reference[case.sample][str(case.level)]
            if len(runs) != 3 or any(
                not run["frozen_path_exact"] or run["fresh_pose_count"] != len(path)
                for run in runs
            ):
                raise RuntimeError(f"kernel timing path parity failed for {case.key}")
            elapsed = min(run["plan_s"] for run in runs)
            plan_source = "four-worker kernel level"
    else:
        elapsed, wall = plan_repeats(args, case, mode)
        selected = read(output / case.path_file)
        path = selected["after_path"]
        plan_source = "four-worker configured wavefront level"
    sliver = evaluated["sliver_gate"]
    area = sliver["initial_reachable_mm2"]
    residue = evaluated["reachable_residue_mm2"]
    coverage = (area - residue) / area if area else 1.0
    order = evaluated["orderliness"]
    cut, noncut, timing = exact_stop(evaluated, path)
    emitted = sum(b["kind"] in CUT and any(a[k] != b[k] for k in ("x", "y", "z_chart_depth"))
                  for a, b in zip(path, path[1:]))
    step_stats = (selected.get("wavefront") or {}).get("stepper") or {}
    checks = (selected.get("counters") or {}).get("chord_checks")
    stepped = step_stats.get("emitted_chords", 0)
    link_checks = selected.get("link_checks") or {}
    feeds = (3000.0, 714.0)
    posted = {}
    posted_status = None
    if case.sample:
        model = read(ROOT / "target/s5" / case.sample / "posted-model.json")["planner_model"]
        feeds = model["cut_feed_mm_min"], model["entry_feed_mm_min"]
        posted = read(output / "after-camcheck.json")
        posted_status = int((output / "posted-status").read_text())
    row = {
        "case": case.family, "variant": case.variant, "level": case.level, "method": mode,
        "coverage_pct": 100.0 * coverage,
        "reachable_initial_mm2": area, "reachable_remaining_mm2": residue,
        "slivers_final": sliver["final_slivers"]["count"],
        "sliver_final_mm2": sliver["final_slivers"]["area_mm2"],
        "slivers_after_pass_peak": max((p["slivers"]["count"] for p in sliver["after_passes"]), default=0),
        "sliver_after_pass_peak_mm2": max((p["slivers"]["area_mm2"] for p in sliver["after_passes"]), default=0),
        "cleanup_passes": sliver["cleanup"]["count"],
        "cleanup_length_mm": sliver["cleanup"]["length_mm"],
        "cleanup_blended_s": sliver["cleanup"]["blended_s"],
        "cleanup_exact_stop_estimate_s": sum(
            block_seconds(path[i - 1], path[i], feeds)
            for p in sliver["after_passes"] if p["cleanup"]
            for i in range(p["first_chord"], p["last_chord"] + 1)
        ),
        "under_half_aim_pct": 100.0 * evaluated["under_half_aim_fraction"],
        "exact_stop_cut_s": cut, "exact_stop_noncut_s": noncut, "exact_stop_source": timing,
        "blended_cut_s": evaluated["cut_s"],
        "blended_noncut_s": evaluated["link_s"] + evaluated["rapid_s"],
        "same_family_crossings": order.get("same_family_cut_crossings"),
        "between_family_crossings": order.get("between_family_cut_crossings"),
        "cut_crossings": order["cut_crossings"], "tiny_moves": order["tiny_move_count"],
        "emitted_cut_chords": emitted, "planner_chord_checks": checks,
        "chord_checks_per_emitted_cut_chord": checks / emitted if emitted and checks is not None else None,
        "stepper_emitted_chords": step_stats.get("emitted_chords"),
        "stepper_evaluations": step_stats.get("evaluations"),
        "stepper_certificates": step_stats.get("certificates"),
        "evaluations_per_stepper_emitted_chord": step_stats["evaluations"] / stepped if stepped else None,
        "stepper_passes": step_stats.get("passes"),
        "stepper_slide_chords": step_stats.get("slide_chords"),
        "stepper_allowance_chords": step_stats.get("allowance_chords"),
        "stepper_tangent_exits": step_stats.get("tangent_exits"),
        "stepper_approach_offers": step_stats.get("approaches"),
        "stepper_inaccessible_approaches": step_stats.get("inaccessible"),
        "plan_s": elapsed, "plan_time_source": plan_source,
        "command_run1_s": wall[0], "command_run2_s": wall[1], "command_run3_s": wall[2],
        "command_scope": ("whole archived schedule" if case.sample and mode == "current"
                          else "schedule through level" if case.sample and mode == "stepper"
                          else "single coupon" if mode != "kernel" else None),
        "non_climb_mm": evaluated.get("verification", {}).get("non_climb_mm"),
        "over_normal_unrecorded_mm": evaluated.get("verification", {}).get("over_normal_unrecorded_mm"),
        "illegal_centre_chords": evaluated.get("verification", {}).get("illegal_centre_chords"),
        "finish_stretch_mm": evaluated.get("finish_stretch_mm"),
        "scheduled_omitted_cut_chords": link_checks.get("omitted_cut_chords"),
        "scheduled_omitted_entry_chords": link_checks.get("omitted_entry_chords"),
        "posted_test_status": posted_status,
        "posted_wrong_direction_mm": evaluated.get("posted", {}).get("contact", {}).get("wrong_direction_mm"),
        "posted_engaged_link_mm": evaluated.get("posted", {}).get("contact", {}).get("engaged_link_mm"),
        "posted_omitted_cut_chords": (posted["omitted_cut_chords"][case.level]
                                      if posted and mode != "kernel" else None),
        "posted_omitted_entry_chords": (posted["omitted_entry_chords"][case.level]
                                        if posted and mode != "kernel" else None),
        "posted_rapid_collisions": (len(posted["baseline_level_stock" if mode == "kernel" else "level_stock"]
                                               [case.level]["rapid_collisions"]) if posted else None),
    }
    return row, sliver["after_passes"], selected, step_stats


def table(path, rows):
    if rows:
        with path.open("w", newline="") as stream:
            fields = list(dict.fromkeys(key for row in rows for key in row))
            writer = csv.DictWriter(stream, fieldnames=fields, lineterminator="\n")
            writer.writeheader()
            writer.writerows(rows)


def report(args, work):
    all_rows, passes, refusals, failures = [], [], [], []
    for case in work:
        matrix = {}
        for mode in ("kernel", "current", "stepper"):
            row, checkpoints, path, step_stats = summarize_case(args, case, mode)
            all_rows.append(row)
            matrix[mode] = row
            for index, checkpoint in enumerate(checkpoints, 1):
                flat = {k: v for k, v in checkpoint.items() if k != "slivers"}
                passes.append(
                    dict(case=case.family, variant=case.variant, level=case.level, method=mode,
                         pass_number=index, **flat,
                         sliver_count=checkpoint["slivers"]["count"],
                         sliver_area_mm2=checkpoint["slivers"]["area_mm2"])
                )
            if mode == "stepper":
                groups = Counter()
                gap_area = Counter()
                for gap in path.get("gaps", []):
                    key = gap["kind"], gap["reason"]
                    groups[key] += 1
                    gap_area[key] += gap.get("area_mm2", 0.0)
                for (kind, reason), count in groups.items():
                    refusals.append(dict(case=case.family, variant=case.variant, category=kind,
                                         reason=reason, count=count,
                                         recorded_gap_area_mm2=gap_area[kind, reason]))
                for category in ("station_refusals", "pass_ends", "retired"):
                    for reason, count in (step_stats.get(category) or {}).items():
                        refusals.append(dict(case=case.family, variant=case.variant, category=category,
                                             reason=reason, count=count))
        current = matrix["current"]["coverage_pct"]
        stepper = matrix["stepper"]["coverage_pct"]
        if case.family in (*COUPONS[:2], "bracket-l3") and stepper < MIN_COVERAGE_RATIO * current:
            failures.append(f"{case.key} {stepper:.2f}% versus {current:.2f}%")
    destination = args.output
    destination.mkdir(exist_ok=True, parents=True)
    table(destination / "metrics.csv", all_rows)
    table(destination / "passes.csv", passes)
    table(destination / "refusals.csv", refusals)
    for name, case, level in (("b", "b-convex-band/base", 0), ("bracket-l3", "bracket-l3", 3),
                              ("mold-l11", "mold-l11", 11)):
        image = args.scratch / "replay" / "stepper" / case / f"machinist-level-{level}.png"
        if image.is_file():
            shutil.copyfile(image, destination / f"{name}.png")
    print("\n".join(failures) if failures else "coverage gate passed", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("prepare", "current", "stepper", "replay-current",
                                          "replay-stepper", "report"))
    parser.add_argument("--stage", choices=("coupons", "gate", "remaining", "all"), default="gate")
    parser.add_argument("--case", action="append", help="Run selected case keys only")
    parser.add_argument("--scratch", type=Path, default=Path("/tmp/s5-run22s/receipts"))
    parser.add_argument("--baseline-archive", type=Path, default=Path("/tmp/s5-run21p/bitmap-combined"))
    parser.add_argument("--coupon-archive", type=Path, default=Path("/tmp/s5-run20w"))
    parser.add_argument("--baseline", type=Path, default=Path("/tmp/s5-run21p/s5-bitmap"))
    parser.add_argument("--stepper", type=Path, default=ROOT / "cam/spikes/s5-front/target/release/s5")
    parser.add_argument("--kernel-coupon", type=Path, default=Path("/tmp/s5-run22s/kernel-coupon"))
    parser.add_argument("--camcheck", type=Path, default=Path("/tmp/s5-run20u/review/release/deps/chipwise_cam"))
    parser.add_argument("--output", type=Path, default=HERE)
    parser.add_argument("--kernel-reference-timings", type=Path, default=HERE / "kernel-reference-timings.json")
    args = parser.parse_args()
    work = list(cases(args.stage))
    if args.case:
        work = [case for case in work if case.key in args.case]
        if not work:
            parser.error("selected no cases")
    if args.phase == "report":
        args.kernel_reference = (read(args.kernel_reference_timings)
                                 if args.kernel_reference_timings.is_file() else None)
        report(args, work)
    else:
        for case in work:
            if args.phase == "prepare":
                prepare(args, case)
            elif args.phase.startswith("replay-"):
                replay(args, case, args.phase.removeprefix("replay-"))
            else:
                plan(args, case, args.phase)


if __name__ == "__main__":
    main()
