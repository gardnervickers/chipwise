#!/usr/bin/env python3
"""Collect S5 run 20b plans and compare serialized results across builds.

Run from the Chipwise root in nix develop with python available. See plan-time.md
for preparing inputs, binaries and the release s5_after_camcheck harness.
"""
import argparse
from collections import Counter
import json
import os
from pathlib import Path
import re
import subprocess

SPIKE = Path(__file__).resolve().parent
DESIGN = SPIKE.parents[2] / "cam/design/multiaxis/s5/iter4"
SAMPLES = ("bracket", "manifold", "mold")
MODES = ("default", "wavefront")
TIME_FIELDS = {
    "plan_wall_ms", "stage_ms", "solve_ms", "preparation_ms", "discarded_plan_ms",
    "cut_replay_ms", "entry_ms", "family_order_ms", "recovery_ms", "routing_ms",
    "staged_arrival_ms", "wall_ms",
}


def run(args, log, *, model=None, extra=None, timeout=None, check=True):
    env = {key: value for key, value in os.environ.items() if not key.startswith("S5_")}
    env.update(RAYON_NUM_THREADS="1", RUST_TEST_THREADS="1")
    if model is not None:
        env["S5_POST_MODEL"] = str(model)
    if extra:
        env.update(extra)
    log.parent.mkdir(parents=True, exist_ok=True)
    with log.open("w") as out:
        return subprocess.run(args, env=env, stdout=out, stderr=subprocess.STDOUT,
                              timeout=timeout, check=check).returncode


def plan(binary, source, output, mode, model=None):
    flags = ["--fronts", mode] if mode == "wavefront" else []
    run([binary, "plan", source, output, *flags], output / "plan.log",
        model=model, timeout=300)
    expected = {p.stem + "-after.json" for p in source.glob("level-*.json")}
    if not expected or {p.name for p in output.glob("level-*-after.json")} != expected:
        raise ValueError(f"incomplete plan in {output}")


def sample_plans(scratch, build, repeat):
    for mode in MODES:
        for sample in SAMPLES:
            limited = sample == "manifold" and mode == "wavefront"
            source = scratch / "inputs" / (sample + "-wavefront" if limited else sample)
            output = build / mode / "samples" / sample / str(repeat)
            model = DESIGN / "run15d" / sample / "after-camcheck.json"
            plan(build / "s5", source, output, mode, model)
            print(f"{build.name} {mode} {sample} run {repeat}", flush=True)


def sample_replays(scratch, build, replay, modes, samples):
    for mode in modes:
        for sample in samples:
            output = build / mode / "samples" / sample / "1"
            limited = sample == "manifold" and mode == "wavefront"
            # The posted replay requires a complete set of files to track source
            # levels. Empty placeholders in a separate directory represent skips.
            receipt = output / "after-camcheck.json"
            if all((output / name).is_file() for name in
                   ("after-camcheck.json", "posted-status.json", "metrics.json")):
                continue
            replay_input = output
            if limited:
                replay_input = output / "posted-skip"
                replay_input.mkdir(exist_ok=True)
                full = scratch / "inputs" / sample
                for level in full.glob("level-*.json"):
                    name = level.stem + "-after.json"
                    source = output / name
                    target = replay_input / name
                    if source.is_file():
                        target.write_bytes(source.read_bytes())
                    else:
                        target.write_text(json.dumps({
                            "after_path": [],
                            "swept_link_certificate_required": True,
                        }) + "\n")
            status = run([replay, "s5_after_camcheck", "--ignored", "--nocapture",
                          "--test-threads=1"], output / "posted.log", check=False,
                         timeout=300, extra={"S5_SAMPLE": sample, "S5_AFTER_DIR": str(replay_input),
                                             "S5_AFTER_CAMCHECK": str(receipt)})
            if not receipt.is_file():
                raise ValueError(f"posted replay emitted no receipt ({status}): {output / 'posted.log'}")
            (output / "posted-status.json").write_text(json.dumps(status) + "\n")
            source = scratch / "inputs" / (sample + "-wavefront" if limited else sample)
            run([build / "s5", "compare", source, output], output / "compare.log", timeout=300)
            print(f"{build.name} {mode} {sample} posted status {status}", flush=True)


def coupon_plans(build):
    for mode in MODES:
        run(["python", SPIKE / "run16.py", "coupon-twins", "--bin", build / "s5",
             "--fronts", mode, "--out", build / mode / "coupons"],
            build / f"coupons-{mode}.log")


def coupon_timing(build, repeat):
    for mode in MODES:
        for source in sorted((SPIKE / "coupons/run16").iterdir()):
            if source.is_dir():
                plan(build / "s5", source, build / mode / "base-timing" / str(repeat) / source.name, mode)
        print(f"{build.name} {mode} coupons run {repeat}", flush=True)


def twin_timing(scratch, build, repeat, names):
    for mode in MODES:
        for name in names:
            inputs = scratch / "baseline" / mode / "coupons" / "inputs" / name
            for source in sorted(inputs.iterdir()):
                if source.is_dir():
                    output = build / mode / "twin-timing" / str(repeat) / name / source.name
                    plan(build / "s5", source, output, mode)
        print(f"{build.name} {mode} selected twins run {repeat}", flush=True)


DECODER = json.JSONDecoder()
MEASURED_FIELD = re.compile(
    r'(?m)^ +("(?P<key>' + "|".join(sorted(TIME_FIELDS | {"legacy_gate_misses"})) + r')"): '
)


def comparable(path):
    data = path.read_bytes()
    if path.name != "metrics.json" and not path.name.endswith("-after.json"):
        return data
    text = data.decode()
    # Replace only the named values. Preserve all other serialized bytes,
    # including float spellings, field order, whitespace, and path metadata.
    output = []
    pos = 0
    for match in MEASURED_FIELD.finditer(text):
        if match.start() < pos:
            continue
        value, end = DECODER.raw_decode(text, match.end())
        output.append(text[pos:match.end()])
        if match.group("key") == "legacy_gate_misses":
            output.append(json.dumps([gate for gate in value if gate != "plan time"]))
        else:
            output.append("null")
        pos = end
    output.append(text[pos:])
    return "".join(output).encode()


def files(build, mode):
    for path in (build / mode).glob("coupons/corpus/*/*/**/*"):
        if path.is_file() and (path.name.startswith("reach-") or path.name.endswith("-after.json")
                              or path.name in {"metrics.json", "state.json"}):
            yield path.relative_to(build)
    for sample in SAMPLES:
        for path in (build / mode / "samples" / sample / "1").glob("*.json"):
            yield path.relative_to(build)


def compare(before, after):
    for mode in MODES:
        expected = set(files(before, mode))
        actual = set(files(after, mode))
        if expected != actual:
            raise ValueError(f"{mode} missing: {expected - actual}; extra: {actual - expected}")
        counts = Counter()
        for relative in sorted(expected):
            name = relative.name
            if name.endswith("-after.json"):
                category = "coupon paths" if "coupons" in relative.parts else "sample paths"
            else:
                category = name
            counts[category] += 1
            first = comparable(before / relative)
            second = comparable(after / relative)
            if first != second:
                (after / "difference-before.json").write_bytes(first)
                (after / "difference-after.json").write_bytes(second)
                raise ValueError(f"identity failed: {relative}")
        if counts["coupon paths"] != 144 or counts["sample paths"] != (35 if mode == "wavefront" else 37):
            raise ValueError(f"incomplete {mode} corpus: {counts}")
        if counts["after-camcheck.json"] != 3 or counts["posted-status.json"] != 3:
            raise ValueError(f"incomplete {mode} posted replay: {counts}")
        if counts["metrics.json"] != 147 or counts["state.json"] != 144 or counts["reach-0.json"] != 144:
            raise ValueError(f"incomplete {mode} comparison: {counts}")
        print(mode, dict(sorted(counts.items())), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scratch", type=Path)
    parser.add_argument("build")
    parser.add_argument("phase", choices=("samples", "replay", "coupons", "timing", "compare"))
    parser.add_argument("--replay", type=Path)
    parser.add_argument("--mode", choices=MODES, action="append")
    parser.add_argument("--sample", choices=SAMPLES, action="append")
    parser.add_argument("--against", default="baseline")
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--twins-of", action="append")
    args = parser.parse_args()
    scratch = args.scratch.resolve()
    build = scratch / args.build
    if args.phase == "samples":
        sample_plans(scratch, build, args.repeat)
    elif args.phase == "replay":
        if args.replay is None:
            parser.error("replay requires the release s5_after_camcheck test binary via --replay")
        sample_replays(
            scratch, build, args.replay.resolve(), args.mode or MODES, args.sample or SAMPLES,
        )
    elif args.phase == "coupons":
        coupon_plans(build)
    elif args.phase == "timing":
        if args.twins_of:
            twin_timing(scratch, build, args.repeat, args.twins_of)
        else:
            coupon_timing(build, args.repeat)
    else:
        compare(scratch / args.against, build)


if __name__ == "__main__":
    main()
