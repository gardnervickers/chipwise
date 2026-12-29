"""Compare Waterline probe artifacts without conflating time and finish."""
import argparse
import hashlib
import json
from pathlib import Path


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def load_run(path, allow_measurement_error):
    with (path / "outcome.jsonl").open() as stream:
        rows = [json.loads(line) for line in stream]
    if len(rows) != 1:
        raise ValueError(f"{path}: expected exactly one coupon, found {len(rows)}")
    row = rows[0]
    if "error" in row:
        raise ValueError(f"{path}: {row['error']}")
    if not row["verify"]["replay_posted"]:
        raise ValueError(f"{path}: missing posted replay")
    if len(row["measurement"]) != 3:
        issue = row.get("measurement_error")
        if not (allow_measurement_error and issue):
            raise ValueError(f"{path}: {issue or 'missing posted-motion measurements'}")
    assets = {
        "input.step": digest(path / "input.step"),
        "job.json": digest(path / "job.json"),
        "import-mesh.json": digest(path / "import-mesh.json"),
        "decoded-motion.txt": digest(path / "decoded-motion.txt"),
        **{file.name: digest(file) for file in sorted(path.glob("*.ngc"))},
    }
    if sum(name.endswith(".ngc") for name in assets) != row["verify"]["released_files"]:
        raise ValueError(f"{path}: release count does not match the NC files")
    return row, assets


def summarize(row):
    summary = {
        "case": row["case"],
        "mesh_limit_mm": row["mesh_limit_mm"],
        "plan_ms": row["plan_ms"],
        "cut_passes": row["cut_passes"],
        "cut_segments": row["cut_segments"],
        "cut_length_mm": row["cut_length_mm"],
        "modeled_s": row["verify"]["machine_s"],
        "releases": row["verify"]["released_files"],
    }
    if "measurement_error" in row:
        summary["measurement_error"] = row["measurement_error"]
        return summary
    finest = row["measurement"][-1]
    previous = row["measurement"][-2]
    crest = finest["interpass"]
    sampled = (row["crest_readout"] or {}).get("sampled") or {}
    core = [phase["core"] for phase in finest["form"]]
    edge = [phase["edge"] for phase in finest["form"]]
    return {
        **summary,
        "crest_p95_um": 1000 * crest["p95_mm"],
        "crest_max_um": 1000 * crest["max_mm"],
        "crest_resolution_delta_um": 1000 * abs(
            crest["max_mm"] - previous["interpass"]["max_mm"]
        ),
        "valid_trace_mm": crest["valid_trace_mm"],
        "bracketed_mm": crest["bracketed_mm"],
        "wide_bracket_mm": crest["wide_bracket_mm"],
        "other_unbracketed_mm": crest["other_unbracketed_mm"],
        "app_unbracketed": sampled.get("unbracketed"),
        "app_unsampled_runs": sampled.get("unsampledRuns"),
        "core_swept_mm2": [phase["swept_area_mm2"] for phase in core],
        "core_min_um": 1000 * min(phase["min_signed_mm"] for phase in core),
        "core_max_um": 1000 * max(phase["max_signed_mm"] for phase in core),
        "edge_above_50um_mm2": [phase["above_50um_mm2"] for phase in edge],
        "edge_max_um": 1000 * max(phase["max_signed_mm"] for phase in edge),
    }


def compare(left, right):
    left_row, left_assets = left
    right_row, right_assets = right
    timings = {"import_ms", "plan_ms"}
    return {
        "changed_artifacts": sorted(name for name in left_assets.keys() | right_assets.keys()
                                    if left_assets.get(name) != right_assets.get(name)),
        "changed_outcome_fields": sorted(
            name for name in (left_row.keys() | right_row.keys()) - timings
            if left_row.get(name) != right_row.get(name)
        ),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--allow-measurement-error", action="store_true",
        help="compare released motion and replay when the independent oracle refused",
    )
    parser.add_argument("runs", metavar="RUN", type=Path, nargs="+")
    args = parser.parse_args()
    results = {path.name: load_run(path, args.allow_measurement_error) for path in args.runs}
    first = results[args.runs[0].name]
    print(json.dumps({
        "runs": {name: {"summary": summarize(row), "digests": assets}
                 for name, (row, assets) in results.items()},
        "against_first": {name: compare(first, result)
                          for name, result in results.items()
                          if name != args.runs[0].name},
    }, indent=2))


if __name__ == "__main__":
    main()
