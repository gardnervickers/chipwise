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

SPIKE = Path(__file__).resolve().parent
ROOT = SPIKE.parents[2]
BIN = SPIKE / "target/release/s5"
OUT = SPIKE / "out/run16"
COUPONS = SPIKE / "coupons/run16"
REPORT = ROOT / "cam/design/multiaxis/s5/iter4/run16"
RUN15 = REPORT.with_name("run15d")
SAMPLES = {"bracket-l4": 4, "manifold-l5": 5, "mold-l11": 11}
TWINS = ("rotate", "shift", "mirror", "double")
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
    if len(cases) != 13 + (len(SAMPLES) if include_real else 0):
        raise RuntimeError("Expected thirteen coupon fixtures")
    return cases


def plan(source, out, workers, model=None, probes=None):
    out.mkdir(parents=True, exist_ok=True)
    log = out / "run.log"
    log.write_text("")
    spike(["plan", source, out, "--fronts", "harmonic-trial"], workers, log, model, probes)


def audit(task, probes=None):
    name, level, variant, source = task
    out = OUT / "corpus" / name / variant
    image = f"machinist-level-{level}.png"
    state = {"plan": "pass", "tagged_replay": "pass"}
    log = out / "run.log"
    try:
        plan(source, out, 1, probes=probes)
    except RuntimeError:
        state = {"plan": "fail", "tagged_replay": "unavailable",
                 "diagnostics": log.read_text().strip()}
        spike(["coupons", "render-input", source, out], log=log)
    else:
        replay = ["compare", source, out, "--levels", str(level)]
        try:
            spike(replay, log=log)
        except RuntimeError:
            diagnostics = log.read_text().strip().splitlines()[-1]
        else:
            receipt = next(row for row in read(out / "metrics.json")["levels"] if row["level"] == level)
            gap = receipt["after"].get("evaluation_gap") or receipt["before"].get("evaluation_gap")
            diagnostics = gap["reason"] if gap else None
        if diagnostics:
            state["tagged_replay"] = "fail"
            state["diagnostics"] = diagnostics
            if "lead tag must cover only in-plane" not in diagnostics:
                (out / "state.json").write_text(json.dumps(state, indent=2) + "\n")
                print(f"{name} {variant}: {state['plan']}/{state['tagged_replay']}", flush=True)
                return
            # Keep the original path and failed metadata. Measure the emitted
            # geometry on a copy with lead tags removed, labelled separately.
            fallback = out / "without-lead-tags"
            fallback.mkdir(exist_ok=True)
            filename = f"level-{level}-after.json"
            artifact = read(out / filename)
            state["malformed_lead_chords"] = malformed_leads(artifact, read(source / f"level-{level}.json")["depth"])
            artifact["lead_tags"] = []
            (fallback / filename).write_text(json.dumps(artifact))
            spike(["compare", source, fallback, "--levels", str(level)], log=log)
            shutil.copyfile(fallback / image, out / image)
        spike(["coupons", "reach", source, out], log=log)
    (out / "state.json").write_text(json.dumps(state, indent=2) + "\n")
    pictures = REPORT / name
    pictures.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(out / image, pictures / f"{variant}.png")
    print(f"{name} {variant}: {state['plan']}/{state['tagged_replay']}", flush=True)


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


def coupon_twins():
    """Run all five variants of each synthetic coupon with one process at a time."""
    OUT.mkdir(parents=True, exist_ok=True)
    for name, level, source in setups(False):
        dest = OUT / "inputs" / name
        spike(["coupons", "twins", source, dest], log=OUT / "twins-input.log")
        audit((name, level, "base", source))
        for variant in TWINS:
            audit((name, level, variant, dest / variant))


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
    parser.add_argument("phase", choices=("baseline", "twins", "coupon-twins", "determinism", "scheduled-determinism"))
    parser.add_argument("--out", type=Path, help="receipt directory for coupon-twins")
    parser.add_argument("--bin", type=Path, default=BIN)
    args = parser.parse_args()
    phase = args.phase
    BIN = args.bin.resolve()
    if args.out and phase != "coupon-twins":
        parser.error("--out requires coupon-twins")
    if phase == "coupon-twins":
        OUT = (args.out or SPIKE / "out/run18-coupons").resolve()
        REPORT = OUT / "pictures"
        coupon_twins()
        return
    if phase == "baseline":
        audit_corpus(False)
    elif phase == "twins":
        audit_corpus(True)
    else:
        determinism(phase == "scheduled-determinism")


if __name__ == "__main__":
    main()
