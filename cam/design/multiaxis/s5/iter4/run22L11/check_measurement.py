#!/usr/bin/env python3
"""Check that the diagnostic plan has the same geometry and notices as run22L10."""
import argparse
import json
from pathlib import Path

KEYS = (
    "after_path", "pass_tags", "lead_tags", "path_exceptions", "link_tags",
    "incoming", "gaps", "fallbacks", "finish_stretches",
)

def read(path):
    return json.loads(path.read_bytes())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scratch", type=Path, default=Path("/tmp/s5-run22L11"))
    parser.add_argument("--reference", type=Path, default=Path("/tmp/s5-run22L10/tracker-on/tracker"))
    parser.add_argument("--sample", choices=["mold", "manifold"], nargs="+",
                        default=["mold", "manifold"])
    parser.add_argument("--partial", action="store_true")
    args = parser.parse_args()
    for sample in args.sample:
        candidate = args.scratch / sample / "plan"
        reference = args.reference / sample / "plan-1"
        paths = list(reference.glob("level-*-after.json"))
        if not paths:
            parser.error(f"no reference plans in {reference}")
        levels = 0
        switches = 0
        for source in sorted(paths, key=lambda path: int(path.name.split("-")[1])):
            suspect = candidate / source.name
            if args.partial and not suspect.is_file():
                continue
            plan = read(suspect)
            expected = read(source)
            different = [key for key in KEYS if plan.get(key) != expected.get(key)]
            if different:
                raise ValueError(f"{sample}/{source.name} differs in {', '.join(different)}")
            footprints = (plan.get("wavefront") or {}).get("fallback_footprints", [])
            traced = [(row["kind"], row["location"]) for row in footprints]
            published = [(row["kind"], row["location"]) for row in expected["fallbacks"]
                         if row["kind"] in ("tracker_region_fallback", "tracker_wall_fallback")]
            if traced != published:
                raise ValueError(f"{sample}/{source.name} does not pair every handoff")
            switches += len(traced)
            levels += 1
        print(f"{sample}: {levels}/{len(paths)} levels match, {switches} paired handoffs")


if __name__ == "__main__":
    main()
