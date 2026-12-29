#!/usr/bin/env python3
"""Collect and compare advisory quality evidence for fixed saved CAM jobs."""

import argparse
from collections import Counter
import csv
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
QUALITY = ROOT / "cam" / "acceptance" / "quality"
MANIFEST = QUALITY / "cases.json"
BASELINE = QUALITY / "baseline.json"


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def invalid_constant(value):
    raise ValueError(f"Nonfinite evidence: {value}")


def read_json(path):
    return json.loads(path.read_text(), parse_constant=invalid_constant)


def run(out, binary=None, manifest=MANIFEST, profile="ci"):
    cases = read_json(manifest)
    if not cases or not all(re.fullmatch(r"[a-z0-9][a-z0-9-]*", name) for name in cases):
        raise ValueError("Expected a nonempty manifest with lower-case case IDs")
    out.mkdir()
    env = {**os.environ, "RAYON_NUM_THREADS": os.environ.get("CHIPWISE_QUALITY_THREADS", "2")}
    if binary is None:
        subprocess.run(["cargo", "build", "--locked", "--profile", profile, "-p", "chipwise",
                        "--example", "cut_quality"], cwd=ROOT, env=env, check=True)
        binary = ROOT / os.environ.get("CARGO_TARGET_DIR", "target") / profile / "examples" / "cut_quality"
    else:
        profile = "external binary"
    binary = binary.resolve(strict=True)
    metadata = {
        "collection_head": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
        "binary_sha256": sha256(binary),
        "cargo_lock_sha256": sha256(ROOT / "Cargo.lock"),
        "profile": profile,
        "host": platform.node(),
        "platform": platform.system() + "/" + platform.machine(),
        "rayon_threads": int(env["RAYON_NUM_THREADS"]),
    }
    if metadata["rayon_threads"] < 1:
        raise ValueError("CHIPWISE_QUALITY_THREADS must be positive")
    snapshots = {}
    for name, (step, job) in cases.items():
        paths = ROOT / step, ROOT / job
        inputs = {key: {"path": path, "sha256": sha256(ROOT / path)}
                  for key, path in [("step", step), ("job", job)]}
        case_dir = out / name
        subprocess.run([binary, "--benchmark", *paths, case_dir], cwd=ROOT, env=env,
                       stdout=sys.stderr, timeout=300, check=True)
        report = read_json(case_dir / "benchmark.json")
        if report["schema"] != 1 or report["sha256"] != inputs["step"]["sha256"]:
            raise ValueError(f"{name}: benchmark schema or part identity differs")
        snapshots[name] = {"inputs": inputs, "report": report}
    result = {"schema": 1, "build": metadata, "cases": snapshots}
    (out / "quality.json").write_text(json.dumps(result, allow_nan=False, indent=2) + "\n")
    return result


def records(items, key):
    result = {item[key]: item for item in items}
    if len(result) != len(items):
        raise ValueError(f"Duplicate {key} in benchmark evidence")
    return result


def value(number, digits):
    if number is None:
        return "unmeasured"
    if isinstance(number, bool) or not math.isfinite(number):
        raise ValueError(f"Invalid measurement: {number!r}")
    return f"{number:.{digits}f}"


def change(before, after, digits=2):
    a, b = value(before, digits), value(after, digits)
    return a if a == b else f"{a} → {b}"


def metrics(before, after, fields, changed=False):
    rendered = [(label, change(before.get(key), after.get(key), digits))
                for key, label, digits in fields]
    return ", ".join(f"{label} {delta}" for label, delta in rendered if not changed or " → " in delta)


CUT_FIELDS = [
    ("cut_s", "cut s", 2), ("full_probe_s", "fully sampled s", 2), ("unmeasured_s", "unmeasured s", 2),
    ("air_mm", "air mm", 2), ("air_s", "air s", 2),
    ("angular_mean_deg", "mean contact °", 1), ("angular_peak_deg", "peak contact °", 1),
]
TANGENT_FIELDS = [("sharp_joins", "sharp joins", 0), ("reversals", "reversals", 0),
                  ("measured_joins", "measured joins", 0), ("position_gaps", "position gaps", 0)]


def metrics_cut(before, after, changed=False):
    def with_coverage(row):
        if not row:
            return row
        return {**row, "unmeasured_s": sum(row.get("unmeasured_cut", {}).values())}

    return metrics(with_coverage(before), with_coverage(after), CUT_FIELDS, changed)


def compare(base, candidate, out, allow_job_change=False):
    if base["schema"] != 1 or candidate["schema"] != 1:
        raise ValueError("Unsupported quality snapshot schema")
    cases_a, cases_b = base["cases"], candidate["cases"]
    if cases_a.keys() != cases_b.keys() or not cases_a:
        raise ValueError("Base and candidate must cover the same cases")
    print("# Advisory toolpath quality\n\nMeasurements read baseline → candidate. "
          "Unmeasured indicates missing evidence.\n", file=out)
    for label, side in [("Baseline", base), ("Candidate", candidate)]:
        b = side["build"]
        print(f"- {label} collection {b['collection_head'][:9]} / binary {b['binary_sha256'][:12]} / "
              f"{b['profile']} / {b['platform']} / {b['rayon_threads']} Rayon workers", file=out)
    for name, a in cases_a.items():
        b = cases_b[name]
        if a["inputs"]["step"]["sha256"] != b["inputs"]["step"]["sha256"]:
            raise ValueError(f"{name}: STEP differs. Review and capture a new baseline explicitly.")
        job_changed = a["inputs"]["job"]["sha256"] != b["inputs"]["job"]["sha256"]
        if job_changed and not allow_job_change:
            raise ValueError(f"{name}: saved job differs. Review and capture a new baseline explicitly.")
        report_a, report_b = a["report"], b["report"]
        print(f"\n## {name}\n", file=out)
        if job_changed:
            print("**Input experiment.** The saved job changed. Measurements include that edit.\n", file=out)
        print("Observed wall s · " + metrics(report_a["wall_s"], report_b["wall_s"], [
            (stage, stage, 3) for stage in ("import", "plan", "verify", "post", "observation")]), file=out)
        setups_a, setups_b = (records(report["setups"], "id") for report in (report_a, report_b))
        decisions_a, decisions_b = (records(report["decisions"], "setup") for report in (report_a, report_b))
        for setup in dict.fromkeys([*setups_a, *setups_b, *decisions_a, *decisions_b]):
            sa, sb = setups_a.get(setup, {}), setups_b.get(setup, {})
            da, db = decisions_a.get(setup, {}), decisions_b.get(setup, {})
            compare_setup(setup, sa, sb, da, db, out)


def compare_setup(setup, a, b, da, db, out):
    def state(decision):
        return ("eligible" if decision["eligible"] else "held") if decision else "no decision"

    before, after = state(da), state(db)
    decision = before if before == after else f"{before} → {after}"
    identity = "same" if a.get("program") == b.get("program") else "changed"
    print(f"\n### {setup} · {decision} · replay identity {identity}\n", file=out)
    oa, ob = a.get("observation"), b.get("observation")
    available = (oa is not None, ob is not None)
    if not all(available):
        for label, ok, s in zip(("base", "candidate"), available, (a, b)):
            if not ok:
                print(f"- **{label} unmeasured** ({s.get('skip') or 'setup absent'})", file=out)
    for key in ("pitch", "timing", "tolerance_mm", "transferred", "stock_collisions"):
        if a.get(key) != b.get(key):
            print(f"- {key} {a.get(key)} → {b.get(key)}", file=out)
    # Different lattice dimensions or time models can explain numeric changes.
    if all(available) and any(a[key] != b[key] for key in ("pitch", "timing", "tolerance_mm", "transferred")):
        print("- **Replay basis changed.** See the individual per-build reports.", file=out)
        compare_operations(a, b, da, db, {}, {}, out)
        return
    oa, ob = oa or {}, ob or {}
    if any(available):
        print("- **Motion** · " + metrics(oa, ob, [("cycle_s", "cycle s", 2), ("noncutting_s", "travel s", 2),
                                      ("moves", "moves", 0)]), file=out)
        print("- **Coverage** · " + metrics(oa.get("deviation", {}), ob.get("deviation", {}), [
            ("leftoverVolumeMm3", "remaining excess mm³", 2), ("leftoverMaxMm", "max excess mm", 3),
            ("gougeMaxMm", "max gouge mm", 3),
        ]), file=out)
        tangent_a, tangent_b = oa.get("tangent", {}), ob.get("tangent", {})
        print("- **Continuity** · " + metrics(tangent_a, tangent_b, TANGENT_FIELDS), file=out)
        air_a, air_b = (o.get("air_intervals", {}) for o in (oa, ob))
        if air_a.get("count") or air_b.get("count"):
            print(f"- **Whole-air intervals** · {change(air_a.get('count'), air_b.get('count'), 0)} "
                  "(at least one diameter and 0.5 s each)", file=out)
    for phase in dict.fromkeys([*oa.get("cut", {}), *ob.get("cut", {})]):
        ca, cb = (o.get("cut", {}).get(phase, {}) for o in (oa, ob))
        summary = ("candidate cut evidence unmeasured" if not cb else
                   "baseline cut evidence unmeasured" if not ca else metrics_cut(ca, cb))
        print(f"- {phase} · {summary}", file=out)
    compare_operations(a, b, da, db, oa, ob, out)


def compare_operations(a, b, da, db, oa, ob, out):
    ops_a, ops_b = (records(s.get("ops", []), "id") for s in (a, b))
    before, after = (records(d.get("operations", []), "id") for d in (da, db))
    cut_a, cut_b = (o.get("cut_by_operation", {}) for o in (oa, ob))
    finish_a, finish_b = (o.get("selected_finish", {}) for o in (oa, ob))
    turns_a, turns_b = (o.get("tangent_by_operation", {}) for o in (oa, ob))
    ids = dict.fromkeys([*before, *after, *ops_a, *ops_b])
    names = {op: ops_b.get(op, ops_a.get(op, {})).get("name", op) for op in ids}
    counts = Counter(names.values())
    for op, name in names.items():
        if counts[name] > 1:
            name = f"{name} ({op[:8]})"
        ca, cb = cut_a.get(op, {}), cut_b.get(op, {})
        fa, fb = finish_a.get(op, {}), finish_b.get(op, {})
        status = [(d.get(op, {}).get("requested"), d.get(op, {}).get("planned"),
                   d.get(op, {}).get("emitted")) for d in (before, after)]
        fields = []
        if status[0] != status[1]:
            for label, old, new in zip(("requested", "planned", "emitted"), *status):
                if old != new:
                    states = {True: "yes", False: "no", None: "unavailable"}
                    fields.append(f"{label} {states[old]} → {states[new]}")
        if ca and cb:
            turn = metrics(turns_a.get(op, {}), turns_b.get(op, {}), TANGENT_FIELDS, changed=True)
            fields.extend(part for part in (metrics_cut(ca, cb, changed=True), turn) if part)
            witness = [row.get("largest_air_row") for row in (ca, cb)]
            if all(witness):
                start = [", ".join(value(axis, 3) for axis in row["start"]) for row in witness]
                if start[0] != start[1]:
                    fields.append(f"longest air row start in model mm ({start[0]}) → ({start[1]})")
        elif ca or cb:
            fields.append(f"{'candidate' if ca else 'baseline'} cut evidence unmeasured")
        for key, title in [("move_s_by_operation", "motion s"),
                           ("first_removal_by_operation_mm3", "first removal mm³")]:
            measured = change(oa.get(key, {}).get(op), ob.get(key, {}).get(op))
            if " → " in measured and ca and cb:
                fields.append(f"{title} {measured}")
        if fa or fb:
            fields.append(metrics(fa, fb, [("leftover_above_allowance_mm3", "face excess mm³", 2)]))
            if fa and fb and any(fa[key] != fb[key] for key in ("faces", "extra_threshold_mm")):
                fields.append("face scope changed")
        if fields:
            print(f"- **{name}** · " + " · ".join(fields), file=out)


def timing_csv(result, out):
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(["case", "import_s", "plan_s", "verify_s", "post_s", "observation_s", "programs", "eligible"])
    for name, case in result["cases"].items():
        report = case["report"]
        programs = [s["program"] for s in report["setups"] if s["observation"] is not None]
        complete = len(programs) == len(report["setups"]) and bool(programs)
        eligible = complete and bool(report["decisions"]) and all(d["eligible"] for d in report["decisions"])
        writer.writerow([name, *(report["wall_s"][stage] for stage in ("import", "plan", "verify", "post", "observation")),
                         "+".join(programs) if complete else "", eligible])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    collect = sub.add_parser("run", help="record a fresh process per saved job")
    collect.add_argument("--out", type=Path, required=True)
    collect.add_argument("--binary", type=Path)
    collect.add_argument("--profile", choices=("ci", "quick"), default="ci")
    collect.add_argument("--manifest", type=Path, default=MANIFEST)
    collect.add_argument("--timing-csv", action="store_true")
    compare_args = sub.add_parser("compare", help="compare two saved snapshots")
    compare_args.add_argument("base", type=Path)
    compare_args.add_argument("candidate", type=Path)
    compare_args.add_argument("--allow-job-change", action="store_true",
                              help="explicitly compare edited jobs on the identical STEP")
    sub.add_parser("check", help="record the default corpus and compare with the reviewed baseline")
    args = parser.parse_args()
    try:
        if args.action == "run":
            result = run(args.out.resolve(), args.binary, args.manifest, args.profile)
            if args.timing_csv:
                timing_csv(result, sys.stdout)
        elif args.action == "compare":
            compare(read_json(args.base), read_json(args.candidate), sys.stdout, args.allow_job_change)
        else:
            with tempfile.TemporaryDirectory(prefix="chipwise-quality-") as scratch:
                compare(read_json(BASELINE), run(Path(scratch) / "run"), sys.stdout)
    except (KeyError, TypeError, ValueError, OSError, subprocess.SubprocessError) as error:
        parser.exit(2, f"Quality benchmark: {error}\n")


if __name__ == "__main__":
    main()
