"""Join browser measurements to server events by job and revision.

Run on a single host so epoch times share a clock. Job events are optional.
"""
import argparse
import json
from pathlib import Path


def revision_events(workspace, job, revision):
    path = workspace / job / "events.jsonl"
    if not path.exists():
        return {}
    events = {}
    for line in path.read_text().splitlines():
        entry = json.loads(line)
        if entry.get("revision") != revision:
            continue
        name = entry["event"]
        if name == "job_state_published" and entry.get("state") != "ready":
            continue
        events.setdefault(name, entry["ts_ms"])
    return events


def summarize(run, workspace):
    result = {key: run.get(key) for key in ("label", "openMs", "applyMs", "saveMs", "reopenMs", "errors")}
    result["screenshots"] = run["screenshots"]
    result["camera"] = [a for a in run["actions"] if a["label"] == "camera"]
    result["clicks"] = [
        {"label": c["label"], "accepted": c["accepted"],
         "dy": c["box"]["y"] - c["priorBox"]["y"] if c["box"] else None}
        for c in run["clicks"]
    ]
    phases = []
    for phase in run["phases"]:
        if "end" not in phase:
            continue
        row = {**phase, "verifiedMs": phase["end"] - phase["start"]}
        if workspace:
            ev = revision_events(workspace, phase["id"], phase["rev"])
            start = run["timeOrigin"] + phase["start"]
            row["serverMs"] = {k: ev[k] - start for k in (
                "plan_queued", "plan_started", "plan_completed", "job_state_published",
                "verification_started", "verification_completed") if k in ev}
            if phase["label"] == "burst":
                row["superseded"] = [
                    {"rev": rev, "canceled": "plan_canceled" in prev,
                     "started": "plan_started" in prev, "completed": "plan_completed" in prev}
                    for rev in range(phase["rev"] - 2, phase["rev"])
                    for prev in [revision_events(workspace, phase["id"], rev)]
                ]
        phases.append(row)
    result["phases"] = phases
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--workspace", type=Path)
    args = parser.parse_args()
    report = json.loads(args.report.read_text())
    print(json.dumps({"browser": report["browser"], "failures": report["failures"],
                      "runs": [summarize(r, args.workspace) for r in report["runs"]]},
                     indent=2))
