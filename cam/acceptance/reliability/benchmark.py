#!/usr/bin/env python3
"""Freeze, run and score independently dimensioned Chipwise machining requests."""
import argparse
from collections import Counter
from datetime import datetime, timezone
import json
from pathlib import Path
import platform
import re
import sys

import numpy as np
from time import monotonic
from urllib.error import URLError

from capture import ApiError, Failure, capture, digest, save, server
from cases import PUBLIC
from geometry import generate

ROOT = Path(__file__).resolve().parent
BASELINE_SHA256 = "6868a79ddec32d94a71fa324c6c11ddc3a660a6f522270986a127f6de282e34f"
BASELINE = "46b5c39f7601609fac473c1681ea412e02377a3d"
FAMILIES = {"prismatic", "tight", "mold", "indexed", "wrapped"}


def load(path):
    return json.loads(path.read_text())


def validate(cases):
    names = set()
    if not cases:
        raise ValueError("No cases")
    for case in cases:
        name = case["id"]
        if not re.fullmatch(r"[a-z0-9]+(-[a-z0-9]+)*", name) or name in names:
            raise ValueError(f"Invalid or duplicate case ID {name}")
        names.add(name)
        if case["family"] not in FAMILIES or not case["goal"]:
            raise ValueError(f"Invalid family or missing goal for {name}")
        features = {feature["name"]: feature for feature in case["features"]}
        if len(features) != len(case["features"]) or not case["operations"]:
            raise ValueError(f"Invalid features or missing operations for {name}")
        for op in case["operations"]:
            if not op["features"] or not set(op["features"]) <= features.keys():
                raise ValueError(f"Invalid operation targets for {name}")
            if op["index"] is not None and any(features[target].get("index", 0) != op["index"]
                                               for target in op["features"]):
                raise ValueError(f"Wrong index for {name}")
    return cases


def prepare(args):
    import build123d

    cases = validate(load(args.cases) if args.cases else PUBLIC)
    if args.only:
        selected = set(args.only)
        if not selected <= {case["id"] for case in cases}:
            raise ValueError("Unknown case requested")
        cases = [case for case in cases if case["id"] in selected]
    if args.sealed and Counter(c["family"] for c in cases) != {family: 5 for family in FAMILIES}:
        raise ValueError("A sealed arm must contain five cases in each family")
    args.output.mkdir(mode=0o700, parents=True)
    source = args.output / "source"
    source.mkdir()
    artifacts = {}
    for case in cases:
        model = source / (case["id"] + ".step")
        expected_volume = generate(case, model)
        artifacts[case["id"]] = dict(path=model.name, sha256=digest(model),
                                      volume_mm3=round(expected_volume, 9))
    path = args.output / "manifest.json"
    sources = [*ROOT.glob("*.py"), *ROOT.glob("*.md")]
    save(path, dict(version=1, sealed=args.sealed, cases=cases, source=artifacts,
                    generator={"build123d": build123d.__version__, "numpy": np.__version__},
                    benchmark={file.name: digest(file) for file in sorted(sources)}))
    print(f"frozen {len(cases)} cases, manifest SHA256 {digest(path)}", flush=True)


def run(args):
    root = args.input.resolve()
    path = root / "manifest.json"
    manifest = load(path)
    if manifest["version"] != 1:
        raise ValueError("Unsupported input format")
    cases = validate(manifest["cases"])
    models = {}
    for case in cases:
        source = manifest["source"][case["id"]]
        model = root / "source" / (case["id"] + ".step")
        if source["path"] != model.name or source["sha256"] != digest(model):
            raise ValueError(f"Source digest mismatch for {case['id']}")
        models[case["id"]] = model
    binary = args.binary.resolve()
    binary_sha = digest(binary)
    if binary_sha != args.expect_sha256:
        raise ValueError(f"Wrong supplied binary SHA256 {binary_sha}")
    if args.only:
        if not set(args.only) <= models.keys():
            raise ValueError("Unknown case requested")
        cases = [case for case in cases if case["id"] in args.only]
    out = args.output.resolve()
    out.mkdir(mode=0o700, parents=True)
    save(out / "run.json", dict(version=1, manifest_sha256=digest(path),
                               cases=[c["id"] for c in cases], binary_sha256=binary_sha,
                               revision=BASELINE if binary_sha == BASELINE_SHA256 else args.revision,
                               started_utc=datetime.now(timezone.utc).isoformat(),
                               timeout_s=args.timeout, rayon_threads=2, tokio_threads=2,
                               stock_cache_mib=256, platform=platform.platform(),
                               python=platform.python_version()))
    rows = []
    for case in cases:
        folder = out / case["id"]
        folder.mkdir()
        metrics = {"stage": "import", "state": "captured"}
        start = monotonic()
        try:
            # A new server and workspace for every case. No inherited saved jobs,
            # plan cache, import cache or measured previous case state.
            with server(binary, folder, args.timeout) as api:
                capture(api, case, models[case["id"]], folder, metrics)
        except Failure as error:
            metrics.update(state=error.state, reason=str(error))
        except ApiError as error:
            stage = metrics["stage"]
            save(folder / "api-error.json", {"http": error.code, "body": error.body})
            metrics.update(state="authoring_rejected" if stage in {"author", "setup"} else "api_error",
                           reason=str(error))
        except (TimeoutError, URLError) as error:
            timeout = isinstance(error, TimeoutError) or isinstance(getattr(error, "reason", None), TimeoutError)
            metrics.update(state="timeout" if timeout else "transport_error", reason=str(error))
        metrics["wall_ms"] = round((monotonic() - start) * 1000, 2)
        save(folder / "capture.json", metrics)
        rows.append(dict(id=case["id"], family=case["family"], **metrics))
        if not manifest["sealed"]:
            print(case["id"], metrics["state"], metrics["stage"], flush=True)
    save(out / "capture.json", rows)
    print(f"captured {len(rows)} cases", dict(Counter(row["state"] for row in rows)), flush=True)


def score(args):
    from scoring import score_run
    return score_run(args.input.resolve(), args.run.resolve(), args.check)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    freeze = commands.add_parser("prepare", help="Generate STEP and freeze design before seeing results")
    freeze.add_argument("--output", type=Path, required=True)
    freeze.add_argument("--cases", type=Path, help="Custom JSON case array. Default is the public arm.")
    freeze.add_argument("--sealed", action="store_true")
    freeze.add_argument("--only", nargs="+")
    freeze.set_defaults(action=prepare)
    runner = commands.add_parser("run", help="Capture against one already built binary")
    runner.add_argument("--input", type=Path, required=True)
    runner.add_argument("--output", type=Path, required=True)
    runner.add_argument("--binary", type=Path, required=True)
    runner.add_argument("--expect-sha256", default=BASELINE_SHA256)
    runner.add_argument("--revision", help="Caller-supplied candidate source revision")
    runner.add_argument("--timeout", type=float, default=90, help="Per API stage deadline in seconds")
    runner.add_argument("--only", nargs="+")
    runner.set_defaults(action=run)
    scorer = commands.add_parser("score", help="Independently score saved evidence")
    scorer.add_argument("--input", type=Path, required=True)
    scorer.add_argument("--run", type=Path, required=True)
    scorer.add_argument("--check", action="store_true", help="Exit nonzero if any scored row is not a pass or a specific refusal")
    scorer.set_defaults(action=score)
    controls = commands.add_parser("self-check", help="Run positive, omitted interval and specific refusal controls")

    def self_check(_):
        from scoring import self_check as check
        check()

    controls.set_defaults(action=self_check)
    args = parser.parse_args()
    return args.action(args)


if __name__ == "__main__":
    sys.exit(main())
