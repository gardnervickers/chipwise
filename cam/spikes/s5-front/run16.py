#!/usr/bin/env python3
"""Reproduce the run 16 planar corpus, twins and path determinism checks."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import nullcontext
import hashlib
import json
import math
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys

SPIKE = Path(__file__).resolve().parent
ROOT = SPIKE.parents[2]
BIN = SPIKE / "target/release/s5"
OUT = SPIKE / "out/run16"
COUPONS = SPIKE / "coupons/run16"
REPORT = ROOT / "cam/design/multiaxis/s5/iter4/run16"
RUN15 = REPORT.with_name("run15d")
SAMPLES = {"bracket-l4": 4, "manifold-l5": 5, "mold-l11": 11}
TWINS = ("rotate", "shift", "mirror", "double")
# Construction twins, synthetic coupons only: wall 1 um outside / inside R,
# and built at production dump tolerances.
COUPON_TWINS = TWINS + ("wall-plus", "wall-minus", "dump")
COUPON_COUNT = 19
EXACT_FIT_COUPON = "m-tool-diameter"
REPEATS = ((1, 1), (1, 2), (1, 3), (4, 1), (4, 2), (4, 3))


def spike(args, workers=1, log=None, model=None, probes=None):
    env = dict(os.environ, RAYON_NUM_THREADS=str(workers), RUST_TEST_THREADS=str(workers),
               RUST_BACKTRACE="1")
    for key in tuple(env):
        if key.startswith("S5_"):
            del env[key]
    if model is not None:
        env["S5_POST_MODEL"] = str(model)
    if probes is not None:
        env["S5_ORIENTATION_PROBES"] = str(probes)
    if os.environ.get("S5_WALL_LEADS") == "1":
        env["S5_WALL_LEADS"] = "1"
    context = log.open("a") if log else nullcontext()
    with context as output:
        result = subprocess.run(
            [BIN, *args], env=env, stdout=output,
            stderr=subprocess.STDOUT if output else None, check=False,
        )
    if result.returncode:
        raise RuntimeError(f"s5 {' '.join(map(str, args))} failed: {log}")


def setups(include_real):
    cases = [(path.name, 0, path) for path in sorted(COUPONS.iterdir()) if path.is_dir()]
    if include_real:
        for name, level in SAMPLES.items():
            dest = OUT / "inputs" / name / "base"
            dest.mkdir(parents=True, exist_ok=True)
            sample = name.split("-")[0]
            source = ROOT / "target/s5" / sample / f"level-{level}.json"
            shutil.copyfile(source, dest / source.name)
            cases.append((name, level, dest))
    if len(cases) != COUPON_COUNT + (len(SAMPLES) if include_real else 0):
        raise RuntimeError(f"Expected {COUPON_COUNT} coupon fixtures")
    return cases


def plan(source, out, workers, model=None, probes=None, fronts="harmonic-trial"):
    out.mkdir(parents=True, exist_ok=True)
    log = out / "run.log"
    log.write_text("")
    options = [] if fronts == "default" else ["--fronts", fronts]
    spike(["plan", source, out, *options], workers, log, model, probes)


def audit(task, probes=None, fronts="harmonic-trial"):
    name, level, variant, source = task
    out = OUT / "corpus" / name / variant
    image = f"machinist-level-{level}.png"
    state = {"plan": "pass", "tagged_replay": "pass"}
    log = out / "run.log"
    try:
        plan(source, out, 1, probes=probes, fronts=fronts)
    except RuntimeError:
        state = {"plan": "fail", "tagged_replay": "unavailable",
                 "diagnostics": log.read_text().strip()}
        try:
            spike(["coupons", "render-input", source, out], log=log)
        except RuntimeError as error:
            state["render_gap"] = str(error)
    else:
        replay = ["compare", source, out, "--levels", str(level)]
        try:
            spike(replay, log=log)
        except RuntimeError as error:
            lines = log.read_text().strip().splitlines()
            diagnostics = lines[-1] if lines else str(error)
        else:
            try:
                receipt = next(
                    (row for row in read(out / "metrics.json")["levels"] if row["level"] == level),
                    None,
                )
                if receipt is None:
                    diagnostics = f"missing comparison receipt for level {level}"
                else:
                    gap = receipt["after"].get("evaluation_gap") or receipt["before"].get("evaluation_gap")
                    diagnostics = gap["reason"] if gap else None
            except (OSError, ValueError, KeyError, TypeError) as error:
                diagnostics = f"unreadable comparison receipt: {error}"
        if diagnostics:
            state["tagged_replay"] = "fail"
            state["diagnostics"] = diagnostics
        if diagnostics and "lead tag must cover only in-plane" in diagnostics:
            # Keep the original path and failed metadata. Measure the emitted
            # geometry on a copy with lead tags removed, labelled separately.
            fallback = out / "without-lead-tags"
            fallback.mkdir(exist_ok=True)
            filename = f"level-{level}-after.json"
            artifact = read(out / filename)
            state["malformed_lead_chords"] = malformed_leads(artifact, read(source / f"level-{level}.json")["depth"])
            artifact["lead_tags"] = []
            (fallback / filename).write_text(json.dumps(artifact))
            try:
                spike(["compare", source, fallback, "--levels", str(level)], log=log)
            except RuntimeError as error:
                state["render_gap"] = str(error)
            else:
                if (fallback / image).is_file():
                    shutil.copyfile(fallback / image, out / image)
        try:
            spike(["coupons", "reach", source, out], log=log)
        except RuntimeError as error:
            state["reach_gap"] = str(error)
    if name == EXACT_FIT_COUPON:
        refused = (
            state["plan"] == "pass"
            and state["tagged_replay"] == "pass"
            and exact_fit_refused(out, level)
        )
        state["exact_fit_refusal"] = "pass" if refused else "fail"
    (out / "state.json").write_text(json.dumps(state, indent=2) + "\n")
    if (out / image).is_file():
        pictures = REPORT / name
        pictures.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(out / image, pictures / f"{variant}.png")
    print(f"{name} {variant}: {state['plan']}/{state['tagged_replay']}", flush=True)
    return state


def exact_fit_refused(out, level):
    artifact = read(out / f"level-{level}-after.json")
    gaps = artifact["gaps"]
    return (
        not artifact["after_path"]
        and artifact["reused_entry_chords"] == 0
        and bool(gaps)
        and all(
            gap["kind"] == "exact_fit"
            and "measured clearance " in gap["reason"]
            and gap["area_mm2"] > 0.0
            for gap in gaps
        )
    )


def malformed_leads(artifact, depth):
    path = artifact["after_path"]
    result = []
    for tag in artifact["lead_tags"]:
        motions = 0
        for chord in range(tag["first_chord"], tag["last_chord"] + 1):
            a, b = path[chord - 1:chord + 1]
            lateral = math.hypot(a["x"] - b["x"], a["y"] - b["y"])
            dz = abs(a["z_chart_depth"] - b["z_chart_depth"])
            if math.hypot(lateral, dz) <= 1e-10:
                continue
            motions += 1
            plane = all(abs(p["z_chart_depth"] - depth) <= 1e-3 for p in (a, b))
            kind = b["kind"] in ("Cut", "WallContour", "Lead", "Link")
            if not (plane and dz <= 1e-10 and lateral > 1e-10 and kind):
                result.append({"chord": chord, "from": a, "to": b, "tag": tag})
        if motions == 0:
            result.append({"tag": tag, "reason": "no nonzero motion in lead range"})
    return result


def audit_corpus(include_twins):
    tasks = []
    for name, level, source in setups(include_twins):
        if not include_twins or name in SAMPLES:
            tasks.append((name, level, "base", source))
        if include_twins:
            dest = OUT / "inputs" / name
            log = OUT / "twins-input.log"
            spike(["coupons", "twins", source, dest], log=log)
            tasks.extend((name, level, variant, dest / variant) for variant in TWINS)
    with ThreadPoolExecutor(max_workers=4) as workers:
        list(workers.map(audit, tasks))


def coupon_twins(cases, fronts):
    """Run all eight variants of each synthetic coupon with one process at a time."""
    OUT.mkdir(parents=True, exist_ok=True)
    exact_fit_failures = []
    for name, level, source in cases:
        dest = OUT / "inputs" / name
        transform_log = OUT / "twins-input.log"
        state = audit((name, level, "base", source), fronts=fronts)
        if state.get("exact_fit_refusal") == "fail":
            exact_fit_failures.append("base")
        try:
            spike(["coupons", "twins", source, dest], log=transform_log)
        except RuntimeError as error:
            if name == EXACT_FIT_COUPON:
                exact_fit_failures.extend(COUPON_TWINS)
            for variant in COUPON_TWINS:
                out = OUT / "corpus" / name / variant
                out.mkdir(parents=True, exist_ok=True)
                state = {"plan": "unavailable", "tagged_replay": "unavailable",
                         "diagnostics": str(error)}
                (out / "state.json").write_text(json.dumps(state, indent=2) + "\n")
            print(f"{name}: twin construction gap ({transform_log})", flush=True)
            continue
        for variant in COUPON_TWINS:
            state = audit((name, level, variant, dest / variant), fronts=fronts)
            if state.get("exact_fit_refusal") == "fail":
                exact_fit_failures.append(variant)
    if exact_fit_failures:
        raise RuntimeError(f"{EXACT_FIT_COUPON} exact-fit refusal failed for {', '.join(exact_fit_failures)}")


def read(path):
    return json.loads(path.read_text())


def canonical_path(path):
    """Extract exact serialized path and annotation bytes, omitting measurements."""
    document = path.read_text()
    decoder = json.JSONDecoder()
    keep = ("after_path", "pass_tags", "lead_tags", "link_tags",
            "path_exceptions", "finish_stretches", "incoming")
    fields = []
    for key in keep:
        field = re.search(rf'^  "{key}": ', document, flags=re.M)
        if field is None and key == "incoming":
            fields.append("null")
            continue
        start = field.end()
        _, end = decoder.raw_decode(document, start)
        fields.append(document[start:end])
    return "\n".join(fields).encode()


def deterministic_case(task):
    name, levels, source, model, workers, repeat = task
    family = "scheduled" if model else "isolated"
    out = OUT / "determinism" / family / f"{workers}x{repeat}" / name
    plan(source, out, workers, model)
    paths = [out / f"level-{level}-after.json" for level in levels]
    threads = sorted({read(path)["plan_threads"] for path in paths})
    return name, b"\n".join(map(canonical_path, paths)), threads


def determinism(scheduled):
    cases = []
    if scheduled:
        for name in SAMPLES:
            sample = name.split("-")[0]
            source = ROOT / "target/s5" / sample
            levels = sorted(int(path.stem.split("-")[1]) for path in source.glob("level-*.json"))
            model = RUN15 / sample / "after-camcheck.json"
            cases.append((sample, levels, source, model))
    else:
        cases = [(name, [level], source, None) for name, level, source in setups(True)]
    receipts = {name: {} for name, _, _, _ in cases}
    reference = {}
    all_match = True
    for workers, repeat in REPEATS:
        tasks = [(*case, workers, repeat) for case in cases]
        with ThreadPoolExecutor(max_workers=workers) as pool:
            for name, contents, internal_threads in pool.map(deterministic_case, tasks):
                first = reference.setdefault(name, contents)
                match = first == contents
                all_match &= match
                receipts[name][f"{workers}x{repeat}"] = {
                    "bytes": len(contents),
                    "sha256": hashlib.sha256(contents).hexdigest(),
                    "matches_first": match,
                    "spike_threads": internal_threads,
                }
        print(f"Determinism {workers}x{repeat} complete", flush=True)
    dest = REPORT / ("scheduled-determinism.json" if scheduled else "determinism.json")
    dest.write_text(json.dumps(receipts, indent=2) + "\n")
    if not all_match:
        raise RuntimeError(f"Path bytes changed. See {dest}")


def main():
    global OUT, BIN, REPORT
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("baseline", "twins", "coupon-twins", "posted-coupon-twins",
                                          "determinism", "scheduled-determinism"))
    parser.add_argument("--out", type=Path, help="receipt directory for coupon-twins")
    parser.add_argument("--coupon-dir", type=Path, help="input corpus for coupon-twins")
    parser.add_argument("--coupon", action="append", help="coupon directory name to run, repeatable")
    parser.add_argument("--fronts", choices=("default", "harmonic-trial", "wavefront"),
                        help="planner mode for coupon-twins (historical default: harmonic-trial)")
    parser.add_argument("--coupon-poster", type=Path, help="native NC verifier for posted-coupon-twins")
    parser.add_argument("--link-choice", action="store_true",
                        help="enable removal-free link choice in posted-coupon-twins")
    parser.add_argument("--bin", type=Path, default=BIN)
    args = parser.parse_args()
    phase = args.phase
    BIN = args.bin.resolve()
    if phase == "posted-coupon-twins":
        if args.coupon or args.fronts or not args.coupon_poster:
            parser.error("posted-coupon-twins requires --coupon-poster and runs the full wavefront matrix")
        command = [
            sys.executable, SPIKE / "tests/post_coverage/audit.py", "--stage", "coupons",
            "--mode", "flag-off", "--spike", BIN, "--coupon-poster", args.coupon_poster.resolve(),
            "--out", (args.out or SPIKE / "out/posted-coupon-twins").resolve(),
        ]
        if args.coupon_dir:
            command.extend(("--extra-fixtures", args.coupon_dir.resolve()))
        if args.link_choice:
            command.append("--link-choice")
        raise SystemExit(subprocess.run(command, check=False).returncode)
    if args.coupon_poster or args.link_choice:
        parser.error("--coupon-poster and --link-choice require posted-coupon-twins")
    if phase != "coupon-twins" and any((args.out, args.coupon_dir, args.coupon, args.fronts)):
        parser.error("--out, --coupon-dir, --coupon and --fronts require coupon-twins")
    if phase == "coupon-twins":
        OUT = (args.out or SPIKE / "out/run18-coupons").resolve()
        REPORT = OUT / "pictures"
        if args.coupon_dir or args.coupon:
            source = (args.coupon_dir or COUPONS).resolve()
            if not source.is_dir():
                parser.error(f"coupon directory does not exist: {source}")
            available = {path.name: path for path in source.iterdir() if path.is_dir()}
            selected = sorted(set(args.coupon or available))
            if not selected:
                parser.error(f"no coupon fixtures in {source}")
            if missing := set(selected) - available.keys():
                parser.error(f"unknown coupons: {', '.join(sorted(missing))}")
            cases = []
            for name in selected:
                fixture = available[name]
                levels = sorted(fixture.glob("level-*.json"))
                if len(levels) != 1 or not levels[0].stem.removeprefix("level-").isdigit():
                    parser.error(f"expected one level dump in {fixture}")
                level = int(levels[0].stem.removeprefix("level-"))
                cases.append((name, level, fixture))
        else:
            cases = setups(False)
        coupon_twins(cases, args.fronts or "harmonic-trial")
        return
    if phase == "baseline":
        audit_corpus(False)
    elif phase == "twins":
        audit_corpus(True)
    else:
        determinism(phase == "scheduled-determinism")


if __name__ == "__main__":
    main()
