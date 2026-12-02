#!/usr/bin/env python3
"""Prepare isolated inputs and blind persona briefs for a CAM acceptance round."""

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import random
import re
import secrets
import shutil
from string import Template
import subprocess
import tempfile
from urllib.parse import urlsplit

from feature_set import capture_feature_set, feature_ids, load_feature_set, render_features, render_snapshot


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
SAMPLES = HERE.parents[1] / "samples"
PARTS = ("bracket", "manifold", "mold", "challenge")
SAMPLE_EXCLUSIONS = {
    # The bracket already has a larger chamfer on some top edges.
    "bracket": {"chamfers"},
    # The manifold is a block and has a hole within the datum keep-out.
    "manifold": {"tabs", "exclude-region"},
    # The mold has no top holes, and the datum corner lies in the lowered half.
    "mold": {"tabs", "chamfers", "exclude-region"},
}
MODE_GUIDANCE = {
    "smoke": "Judge the posted job for unsafe or contradictory output. A disclosed coverage gap can be "
             "acceptable if you would run the posted scope as-is. Use BLOCKED if an absent feature keeps "
             "you from running the job.",
    "goal": "Judge whether you would run the complete posted job as-is and whether it meets the challenge.",
}


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def write_summary(path, manifest):
    lines = [
        f"# Persona round {manifest['round']}",
        "",
        f"Mode `{manifest['mode']}`. [Workbench feature set](feature-set.md)",
        "",
        "<!-- trial-verdicts -->",
        "",
        "| Trial | Challenge | Persona | Verdict | Missing features | False ready |",
        "| --- | --- | --- | --- | --- | --- |",
    ]
    for trial in manifest["trials"]:
        lines.append(f"| [{trial['part']}]({trial['id']}/brief.md) | {trial['challenge']} | "
                     f"{trial['persona']} | Pending | Pending | Pending |")
    lines.extend(("", "<!-- /trial-verdicts -->", "",
                  "[Round workbench event counts](events/summary.md) are recorded during program scoring."))
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def eligible_challenges(catalog, part, spec=None):
    if spec is None:
        excluded = SAMPLE_EXCLUSIONS[part]
    else:
        excluded = set()
        if spec["blank_kind"] != "plate":
            excluded.add("tabs")
        if any(feature["kind"] in {"chamfer", "fillet"} for feature in spec["features"]):
            excluded.add("chamfers")
    return [challenge for challenge in catalog if challenge["id"] not in excluded]


def round_id(value):
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*", value):
        raise argparse.ArgumentTypeError("use letters, numbers, dots, underscores or hyphens")
    return value


def server_url(value):
    try:
        url = urlsplit(value)
        if url.scheme in ("http", "https") and url.hostname and (url.port is None or url.port > 0):
            return value
    except ValueError:
        pass
    raise argparse.ArgumentTypeError("supply a valid HTTP(S) workbench URL")


def goal_candidates(candidates, supported, part, selected):
    gaps = {challenge["id"]: set(challenge["required_features"]) - supported for challenge in candidates}
    eligible = [challenge for challenge in candidates if not gaps[challenge["id"]]]
    if not eligible and selected:
        details = "; ".join(f"{challenge} needs {', '.join(sorted(missing))}"
                            for challenge, missing in gaps.items())
        raise ValueError(f"No eligible goal challenge for {part}: {details or 'no geometry-compatible challenges'}")
    return eligible


def prepare_round(args):
    seed = args.seed if args.seed is not None else secrets.randbits(64)
    assignment = random.Random(seed)
    default_part_seed = assignment.getrandbits(64)
    part_seed = default_part_seed if args.part_seed is None else args.part_seed
    catalog = read_json(HERE.parent / "challenges.json")
    personas = assignment.sample(read_json(HERE / "personas.json"), k=len(PARTS))
    template = Template((HERE / "persona-brief.md").read_text(encoding="utf-8"))
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    output_root = args.output_root.expanduser().resolve()
    destination = output_root / "rounds" / args.round
    if destination.exists():
        raise FileExistsError(f"Round already exists at {destination}")
    if args.feature_set is None:
        if not args.server_commit or not args.server_commit.strip():
            raise ValueError("Supply --server-commit for live capture or --feature-set FILE for offline preparation.")
        snapshot = capture_feature_set(args.server_url, args.server_commit)
    else:
        snapshot = load_feature_set(args.feature_set.expanduser())
        if args.server_commit is not None and args.server_commit != snapshot["server_commit"]:
            raise ValueError("--server-commit differs from the commit in --feature-set FILE")
    supported = feature_ids(snapshot)
    features = render_features(snapshot)
    destination.parent.mkdir(parents=True, exist_ok=True)
    manifest = {
        "version": 1,
        "round": args.round,
        "mode": args.mode,
        "created_utc": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "harness_commit": commit,
        "server_commit": snapshot["server_commit"],
        "server_url": args.server_url,
        "server_event_dir": str(args.server_event_dir.expanduser().resolve() if args.server_event_dir
                                else output_root / "server" / args.round / "jobs"),
        "seed": seed,
        "part_seed": part_seed,
        "budget": args.budget,
        "trials": [],
    }
    with tempfile.TemporaryDirectory(dir=destination.parent) as temporary:
        staging = Path(temporary) / destination.name
        inputs = staging / "parts"
        inputs.mkdir(parents=True)
        for part, persona in zip(PARTS, personas, strict=True):
            selected = args.part in (None, part)
            spec_path = None
            if part == "challenge":
                if not selected:
                    break
                from make_challenge_part import generate_part

                step, spec_path = generate_part(part_seed, inputs)
                candidates = eligible_challenges(catalog, part, read_json(spec_path))
            else:
                candidates = eligible_challenges(catalog, part)
            if args.mode == "goal":
                candidates = goal_candidates(candidates, supported, part, selected)
            if not candidates and not selected:
                continue
            challenge = assignment.choice(candidates)
            if not selected:
                continue
            if part != "challenge":
                step = inputs / f"{part}.step"
                shutil.copyfile(SAMPLES / step.name, step)
            part_file = step.relative_to(staging)
            trial_id = f"{part}-{persona['id']}"
            trial = staging / trial_id
            (trial / "screens").mkdir(parents=True)
            brief = template.substitute(
                persona_name=persona["name"],
                shop_background=persona["shop_background"],
                cam_experience=persona["cam_experience"],
                temperament=persona["temperament"],
                part_path=destination / part_file,
                challenge_text=challenge["text"],
                server_url=args.server_url,
                output_dir=destination / trial_id,
                budget=args.budget,
                feature_set=features,
                mode=args.mode,
                mode_guidance=MODE_GUIDANCE[args.mode],
            )
            (trial / "brief.md").write_text(brief, encoding="utf-8")
            manifest["trials"].append({
                "id": trial_id,
                "part": part,
                "part_file": str(part_file),
                "part_spec": str(spec_path.relative_to(staging)) if spec_path else None,
                "persona": persona["id"],
                "challenge": challenge["id"],
            })
        write_json(staging / "manifest.json", manifest)
        write_json(staging / "feature-set.json", snapshot)
        (staging / "feature-set.md").write_text(render_snapshot(snapshot), encoding="utf-8")
        write_summary(staging / "summary.md", manifest)
        staging.rename(destination)
    return destination


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("round", type=round_id, help="new round directory name")
    parser.add_argument("--seed", type=int, help="round seed (default: choose and record one)")
    parser.add_argument("--part-seed", type=int, help="override the generated part seed")
    parser.add_argument("--part", choices=PARTS, help="prepare only one part, for a dry run")
    parser.add_argument("--mode", choices=MODE_GUIDANCE, default="smoke", help="round mode (default: smoke)")
    parser.add_argument("--server-url", type=server_url, default="http://127.0.0.1:8793/")
    parser.add_argument("--server-commit", help="commit printed by tryout-refresh.py (required for live capture)")
    parser.add_argument("--feature-set", type=Path, metavar="FILE",
                        help="reuse a captured feature-set.json without querying the server")
    parser.add_argument("--server-event-dir", type=Path,
                        help="server event log root (default: OUTPUT_ROOT/server/ROUND/jobs)")
    parser.add_argument("--output-root", type=Path, default=Path("~/chipwise-trials"))
    parser.add_argument("--budget", default="45 minutes or 60 tool rounds, whichever comes first")
    args = parser.parse_args(argv)
    try:
        print(prepare_round(args))
    except (OSError, ValueError, RuntimeError, KeyError, TypeError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"new_round: {error}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
