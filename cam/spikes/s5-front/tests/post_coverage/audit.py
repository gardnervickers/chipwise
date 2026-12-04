#!/usr/bin/env python3
"""Gate each S5 input cut through final scheduling and decoded NC posting."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import math
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[5]
SPIKE = ROOT / "cam/spikes/s5-front"
POST_MODELS = ROOT / "cam/design/multiaxis/s5/iter4/run15d"
CAMCHECK_SHA = "c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3"
PRODUCTION_PIN = "4605c8c2"
ENDPOINT_TOLERANCE_MM = 0.00025
CUT_KINDS = {"Cut", "WallContour"}
COUPONS = ("e", "o", "t", "u", "p", "r", "f", "d")
VARIANTS = ("base", "rotate", "shift", "mirror", "double", "wall-plus", "wall-minus", "dump")
SAMPLES = ("bracket", "mold", "manifold")
MODES = ("flag-off", "flag-on")
TRACKER_AUTO = "tracker-auto"
COUPON_TIMEOUT_S = 300


def read(path):
    return json.loads(path.read_bytes())


def write(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")


def xyz(point):
    return (point["x"], point["y"], point["z_chart_depth"])


def require(condition, message):
    if not condition:
        raise ValueError(message)


def artifact_coverage(path):
    """Return both byte-exact source mapping and all omission witnesses."""
    doc = read(path)
    checks = doc["link_checks"]
    source_rows = checks.get("input_cut_edges", [])
    require(source_rows or not checks["input_cut_chords"], f"{path} lacks the opt-in source trace")
    cuts = checks.get("posted_cut_map", [])
    noncuts = checks.get("posted_noncuts_map", [])
    edges = {row["source_chord"]: row for row in source_rows}
    require(len(edges) == len(source_rows), f"{path} contains duplicate source cut IDs")
    # input_cut_chords includes the ordered source attempt. The opt-in receipt
    # independently lists the original planned source, before any reorder.
    posted_path = doc["after_path"]
    expected = {i for i, row in edges.items() if xyz(row["from"]) != xyz(row["to"])}
    seen_sources, seen_posted = set(), set()
    demoted = []
    for rows, removal_free in ((cuts, False), (noncuts, True)):
        for row in rows:
            i = row["source_chord"]
            j = row["posted_chord"]
            require(i in edges and i not in seen_sources, f"{path} invalid or repeated source cut {i}")
            require(0 < j < len(posted_path) and j not in seen_posted,
                    f"{path} invalid or repeated posted chord {j}")
            seen_sources.add(i)
            seen_posted.add(j)
            src = edges[i]
            require(xyz(src["from"]) == xyz(posted_path[j - 1])
                    and xyz(src["to"]) == xyz(posted_path[j]),
                    f"{path} source cut {i} changed XYZ at posted chord {j}")
            kind = posted_path[j]["kind"]
            if removal_free:
                require(row.get("reason") == "certified_removal_free_feed" and kind == "Link",
                        f"{path} lacks an explicit exact fed replay receipt for source cut {i}")
                if i in expected:
                    demoted.append(j)
            else:
                require(kind in CUT_KINDS, f"{path} source cut {i} lost cut intent at chord {j}")

    exported = [j for j, p in enumerate(posted_path[1:], 1) if p["kind"] in CUT_KINDS]
    nonzero = [j for j in exported if xyz(posted_path[j - 1]) != xyz(posted_path[j])]
    missing = sorted(expected - seen_sources)
    return {
        "input_cut_chords": len(edges),
        "input_zero_length_cut_chords": len(edges) - len(expected),
        "matched_source_cut_chords": len(expected & seen_sources),
        "certified_removal_free_posted_chords": sorted(demoted),
        "missing_source_cut_chords": missing,
        "planner_omissions": checks["omitted_cut_chords"],
        "planner_omission_witnesses": checks["omitted_chords"],
        "planner_omitted_entry_chords": checks["omitted_entry_chords"],
        "exported_cut_chords": len(exported),
        "nonzero_exported_cut_chords": nonzero,
    }


def nc_coupon_coverage(path, planner):
    decoded = read(path)
    moves = {row["posted_chord"]: row for row in decoded}
    require(len(decoded) == len(moves), f"{path} contains duplicate decoded NC source IDs")
    missing = sorted(set(
        planner["nonzero_exported_cut_chords"] + planner["certified_removal_free_posted_chords"]
    ) - moves.keys())
    for i in planner["nonzero_exported_cut_chords"]:
        if i in moves:
            require(moves[i]["kind"] == "Cut" and not moves[i]["commanded_rapid"],
                    f"{path} changed cutting feed at chord {i}")
    for i in planner["certified_removal_free_posted_chords"]:
        if i in moves:
            require(moves[i]["kind"] == "Link" and not moves[i]["commanded_rapid"],
                    f"{path} changed certified fed replay at chord {i}")
    max_error = max((move["endpoint_error_mm"] for move in moves.values()), default=0)
    require(max_error <= ENDPOINT_TOLERANCE_MM, f"{path} posted endpoints outside program quantum")
    return {
        "missing_exported_chords_in_nc": missing,
        "maximum_decoded_endpoint_error_mm": max_error,
    }


def nc_sample_coverage(receipt, level, planner):
    row = receipt["cut_chord_coverage"][level]
    require(row["exported_cut_chords"] == planner["exported_cut_chords"],
            f"level {level} reconstructed a different number of exported cuts")
    require(row["reconstructed_cut_moves"] + row["merged_collinear_cut_chords"]
            == len(planner["nonzero_exported_cut_chords"]),
            f"level {level} failed to account for every exported nondegenerate cut")
    require(receipt["omitted_cut_chords"][level] == planner["planner_omissions"],
            f"level {level} disagrees with the planner omission count")
    require(row["maximum_frame_roundtrip_error_mm"] <= ENDPOINT_TOLERANCE_MM,
            f"level {level} reconstruction changed the cut coordinates")
    require(row["maximum_posted_endpoint_error_mm"] <= ENDPOINT_TOLERANCE_MM,
            f"level {level} posted endpoints outside program quantum")
    missing = row["reconstructed_cut_moves_without_posted_motion"]
    require(row["posted_cut_moves"] >= row["reconstructed_cut_moves"] - len(missing),
            f"level {level} decoded move count contradicts its missing cut ranges")
    # An optional exact-source timed receipt provides NC link evidence for any
    # explicit removal-free demotion. Plain cached camcheck only certifies cuts.
    return {
        "missing_exported_chords_in_nc": missing,
        "maximum_decoded_endpoint_error_mm": row["maximum_posted_endpoint_error_mm"],
        "zero_length_exported_cut_chords": row["zero_length_exported_cut_chords"],
    }


def sample_demotions(trace, levels):
    """Prove exported demotions survive as the same fed move in decoded NC."""
    import csv

    expected = {(level, chord): docs[0]["after_path"]
                for level, docs in levels.items()
                for chord in docs[1]["certified_removal_free_posted_chords"]}
    if not expected:
        return {}
    if trace is None or not trace.is_file():
        return {key: "no decoded NC link receipt" for key in expected}
    found = {}
    failed = {}
    with trace.open() as stream:
        for row in csv.DictReader(stream, delimiter="\t"):
            if (not row["chord"] or not row["level"] or row["kind"] != "Link"
                    or row["commanded_rapid"] != "0"):
                continue
            key = int(row["level"]), int(row["chord"])
            if key not in expected:
                continue
            a = tuple(float(row[f"from_{axis}"]) for axis in "xyz")
            b = tuple(float(row[f"to_{axis}"]) for axis in "xyz")
            path = expected[key]
            start, end = xyz(path[key[1] - 1]), xyz(path[key[1]])
            ab = [q - p for p, q in zip(start, end)]
            length_sq = sum(d * d for d in ab)
            for point in (a, b):
                fraction = min(1.0, max(0.0, sum(
                    (p - u) * d for p, u, d in zip(point, start, ab)
                ) / length_sq))
                projection = tuple(u + d * fraction for u, d in zip(start, ab))
                if math.dist(point, projection) > ENDPOINT_TOLERANCE_MM:
                    failed[key] = "decoded fed move left the source chord"
            if key in found and math.dist(found[key][1], a) > ENDPOINT_TOLERANCE_MM:
                failed[key] = "decoded fed source coverage is discontinuous"
            found[key] = (found[key][0], b) if key in found else (a, b)
    for key, path in expected.items():
        j = key[1]
        if key not in found or any(
            math.dist(p, q) > ENDPOINT_TOLERANCE_MM
            for p, q in zip(found[key], (xyz(path[j - 1]), xyz(path[j])))
        ):
            failed[key] = "fed receipt missing or differs from source chord"
    return failed


def result(planner, nc):
    return not (
        planner["planner_omissions"] or planner["missing_source_cut_chords"]
        or nc["missing_exported_chords_in_nc"]
    )


def exec_logged(argv, log, env, timeout=None):
    with log.open("ab") as output:
        output.write(("$ " + " ".join(map(str, argv)) + "\n").encode())
        output.flush()
        proc = subprocess.run(argv, cwd=ROOT, env=env, stdout=output, stderr=subprocess.STDOUT,
                              timeout=timeout)
        return proc.returncode


def post_environment(mode, link_choice=False):
    env = {k: v for k, v in os.environ.items() if not k.startswith("S5_")}
    env.update(RAYON_NUM_THREADS="1", RUST_TEST_THREADS="1", S5_TRACE_CUT_COVERAGE="1")
    if mode == "flag-on":
        env["S5_BITES"] = "1"
    if mode == TRACKER_AUTO:
        env.update(RAYON_NUM_THREADS="4", RUST_TEST_THREADS="8", S5_LEVEL_TRACK="1",
                   S5_LEVEL_FAMILY="auto", S5_LEVEL_BRIDGES="1")
    if link_choice:
        env["S5_LINK_CHOICE"] = "1"
    return env


def coupon_model(input_file):
    level = read(input_file)
    points = [p for ring in level["section"]["stock_polylines"] for p in ring]
    xs, ys = zip(*points)
    r = level["tool_radius"]
    return {"planner_model": {
        "cut_feed_mm_min": 5000.0,
        "entry_feed_mm_min": 714.0,
        "flute_length_mm": 2.0 * r,
        "blank_min": [min(xs), min(ys), level["depth"] - r],
        "blank_max": [max(xs), max(ys), level["top"]],
        "cutter_radius_mm": r,
    }}


def coupon_case(spike, poster, out, mode, name, variant, source):
    folder = out / mode / "coupons" / name / variant
    folder.mkdir(parents=True, exist_ok=True)
    input_file = source / "level-0.json"
    state = {"mode": mode, "case": name, "variant": variant,
             "input_sha256": hashlib.sha256(input_file.read_bytes()).hexdigest()}
    log = folder / "commands.log"
    env = post_environment(mode, args.link_choice)
    model = folder / "model.json"
    after = folder / "level-0-after.json"
    nc = folder / "nc-coverage.json"
    write(model, coupon_model(input_file))
    env["S5_POST_MODEL"] = str(model)
    state["plan_exit"] = exec_logged([spike, "plan", source, folder, "--fronts", "wavefront"],
                                     log, env, timeout=COUPON_TIMEOUT_S)
    if not state["plan_exit"]:
        state["planner"] = artifact_coverage(after)
        state["nc_exit"] = exec_logged([poster, after, model, nc], log, env,
                                       timeout=COUPON_TIMEOUT_S)
        if not state["nc_exit"]:
            state["nc"] = nc_coupon_coverage(nc, state["planner"])
            state["pass"] = bool(state["planner"]["matched_source_cut_chords"]) and result(
                state["planner"], state["nc"]
            )
    return state


def sample_case(args, mode, sample):
    folder = (args.existing_sample_root or args.out) / mode / sample
    state = {"mode": mode, "sample": sample}
    if args.existing_sample_root:
        state["existing_artifacts"] = str(folder)
    else:
        folder.mkdir(parents=True, exist_ok=True)
        log = folder / "commands.log"
        env = post_environment(mode, args.link_choice)
        env["S5_POST_MODEL"] = str(POST_MODELS / sample / "after-camcheck.json")
        env["S5_SAMPLE"] = sample
        env["S5_AFTER_DIR"] = str(folder)
        state["plan_exit"] = exec_logged(
            [args.spike, "plan", args.sections / sample, folder, "--fronts", "wavefront"], log, env
        )
        if state["plan_exit"]:
            return state
        state["camcheck_exit"] = exec_logged(
            [args.camcheck, "s5_after_camcheck", "--ignored", "--nocapture", "--test-threads=1"], log, env
        )
    receipt_path = folder / "after-camcheck.json"
    if not receipt_path.is_file():
        return state
    receipt = read(receipt_path)
    levels = {}
    for path in folder.glob("level-*-after.json"):
        i = int(path.name.split("-")[1])
        levels[i] = (read(path), artifact_coverage(path))
    require(set(levels) == set(range(len(receipt["cut_chord_coverage"]))),
            f"{sample} posted level coverage does not match planned files")
    state["levels"] = {}
    trace = (
        args.timed_trace_root / sample / mode / "candidate.tsv"
        if args.timed_trace_root else None
    )
    failed = sample_demotions(trace, levels)
    for i, (_, planner) in sorted(levels.items()):
        nc = nc_sample_coverage(receipt, i, planner)
        nc["missing_certified_fed_chords_in_nc"] = [
            {"posted_chord": chord, "reason": reason} for (level, chord), reason in failed.items()
            if level == i
        ]
        state["levels"][i] = {"planner": planner, "nc": nc,
                              "pass": result(planner, nc) and not nc["missing_certified_fed_chords_in_nc"]}
    state["pass"] = all(row["pass"] for row in state["levels"].values())
    return state


def build_matrix(args):
    matrix = []
    for letter in args.coupon:
        choices = list((SPIKE / "coupons/run16").glob(f"{letter}-*"))
        if not choices and args.extra_fixtures:
            choices = list(args.extra_fixtures.glob(f"{letter}-*"))
        require(len(choices) == 1, f"missing or ambiguous base fixture {letter}")
        base = choices[0].resolve()
        require((base / "level-0.json").is_file(), f"missing base dump {base}")
        twins = args.out / "inputs" / base.name
        twins.parent.mkdir(parents=True, exist_ok=True)
        code = exec_logged([args.spike, "coupons", "twins", base, twins],
                           args.out / "twins.log", post_environment("flag-off"),
                           timeout=COUPON_TIMEOUT_S)
        require(not code, f"could not generate twins for {base}")
        for variant in args.variant:
            source = base if variant == "base" else twins / variant
            for mode in args.mode:
                matrix.append((mode, base.name, variant, source))
    return matrix


def run_matrix(worker, cases, jobs, report):
    states = []

    def guarded(case):
        try:
            state = worker(*case)
        except (OSError, ValueError, KeyError, IndexError, subprocess.TimeoutExpired) as error:
            state = {"case": list(map(str, case)), "pass": False, "error": str(error)}
        return state

    with ThreadPoolExecutor(max_workers=jobs) as pool:
        for state in pool.map(guarded, cases):
            states.append(state)
            print(json.dumps({k: v for k, v in state.items() if k not in ("planner", "nc", "levels")}),
                  flush=True)
    write(report, states)
    return all(state.get("pass") for state in states)


def coupon_matrix(spike, poster, out, cases, jobs, report):
    return run_matrix(lambda *case: coupon_case(spike, poster, out, *case), cases, jobs, report)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--spike", type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--out", type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--stage", choices=("coupons", "samples", "all"), default="all")
    parser.add_argument("--coupon-poster", type=lambda p: Path(p).resolve())
    parser.add_argument("--extra-fixtures", type=lambda p: Path(p).resolve())
    parser.add_argument("--sections", type=lambda p: Path(p).resolve())
    parser.add_argument("--camcheck", type=lambda p: Path(p).resolve())
    parser.add_argument("--timed-trace-root", type=lambda p: Path(p).resolve())
    parser.add_argument("--existing-sample-root", type=lambda p: Path(p).resolve(),
                        help="audit already generated sample artifacts with source coverage traces")
    parser.add_argument("--coupon", choices=COUPONS, nargs="+", default=COUPONS)
    parser.add_argument("--variant", choices=VARIANTS, nargs="+", default=VARIANTS)
    parser.add_argument("--mode", choices=MODES, nargs="+", default=MODES)
    parser.add_argument("--link-choice", action="store_true")
    parser.add_argument("--sample", choices=SAMPLES, nargs="+", default=SAMPLES)
    parser.add_argument("--jobs", type=int, default=3)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    passed = True
    if args.stage in ("coupons", "all"):
        if not args.coupon_poster:
            parser.error("--coupon-poster is required for coupons")
        passed &= coupon_matrix(args.spike, args.coupon_poster, args.out, build_matrix(args),
                                args.jobs, args.out / "coupon-coverage.json")
    if args.stage in ("samples", "all"):
        if not args.camcheck or (not args.sections and not args.existing_sample_root):
            parser.error("--camcheck and either --sections or --existing-sample-root are required for samples")
        require(hashlib.sha256(args.camcheck.read_bytes()).hexdigest() == CAMCHECK_SHA,
                "pinned camcheck hash mismatch")
        subprocess.run(["git", "diff", "--exit-code", PRODUCTION_PIN, "--", "crates", "cam/samples", "posts"],
                       cwd=ROOT, check=True)
        cases = [(mode, sample) for sample in args.sample for mode in args.mode]
        passed &= run_matrix(lambda *case: sample_case(args, *case), cases, args.jobs,
                             args.out / "sample-coverage.json")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
