#!/usr/bin/env python3
"""Plan the Mold sample with one Cross finish override variant and measure it.

Usage: variants.py --bin BIN --name A --params '{}' --out DIR [--env K=V ...]
Edits the op with PATCH /api/jobs/{id}/ops/{op} {"params": ...} like the
workbench, waits for plan and verification, then reuses analyse.py.
"""

import argparse
import json
import os
import subprocess
import tempfile
import time
import urllib.request
from pathlib import Path

import analyse

OP_NAME = "Cross finish surface"


def call(base, method, path, body=None, rev=None):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(base + path, data=data, method=method)
    if data is not None:
        req.add_header("Content-Type", "application/json")
    if rev is not None:
        req.add_header("If-Match", f'"{rev}"')
    with urllib.request.urlopen(req, timeout=3600) as response:
        return json.loads(response.read())


def settled(base, job_id, rev):
    while True:
        job = call(base, "GET", f"/api/jobs/{job_id}")
        verification = job.get("verification") or {}
        if (
            job["rev"] >= rev
            and job.get("planning") is False
            and (job.get("readiness") or {}).get("state") != "checking"
            and (
                verification.get("current") is True
                or isinstance(verification.get("error"), str)
                or job.get("programEmpty") is True
            )
        ):
            return job
        time.sleep(0.5)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin", required=True)
    parser.add_argument("--name", required=True)
    parser.add_argument("--params", default="{}")
    parser.add_argument("--overrides", default="{}",
                        help="engine overrides for the op, applied to the saved draft")
    parser.add_argument("--step", default="cam/samples/mold.step")
    parser.add_argument("--restore", action="store_true",
                        help="plan the sample, then PUT its own file back with the overrides")
    parser.add_argument("--draft", type=Path,
                        help="saved mold sample job (GET /api/jobs/{id}/file after planning)")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--port", type=int, default=8793)
    parser.add_argument("--env", nargs="*", default=[])
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, **dict(item.split("=", 1) for item in args.env))
    server = subprocess.Popen(
        [args.bin, "serve", "--port", str(args.port), "--workspace",
         tempfile.mkdtemp(prefix="variant-"), "--event-log-dir", "off"],
        stdout=subprocess.DEVNULL,
        env=env,
    )
    base = f"http://127.0.0.1:{args.port}"
    try:
        for _ in range(100):
            try:
                machines = call(base, "GET", "/api/machines")
                break
            except OSError:
                time.sleep(0.2)
        overrides = json.loads(args.overrides)
        if args.draft:
            # The workbench refuses these params on Parallel finish, so set
            # them in the saved draft and reopen it with the STEP.
            draft = json.loads(args.draft.read_text())
            for op in draft["engine"]["operations"]:
                if op.get("name") == OP_NAME:
                    op["overrides"] = {**(op.get("overrides") or {}), **overrides}
                    break
            else:
                raise SystemExit(f"No {OP_NAME} in the draft")
            saved = args.out / "data" / f"mold-{args.name}-draft.json"
            saved.parent.mkdir(parents=True, exist_ok=True)
            saved.write_text(json.dumps(draft))
        started = time.time()
        if args.draft:
            created = json.loads(subprocess.run(
                ["curl", "-sf", "-F", f"file=@{args.step};filename=mold.step",
                 "-F", f"saved=@{saved};type=application/json", base + "/api/jobs"],
                check=True, capture_output=True, text=True).stdout)
        else:
            created = call(base, "POST", "/api/jobs", {"sample": "mold"})
        job_id = created["jobId"]
        job = settled(base, job_id, created["rev"])
        base_wall = time.time() - started
        op = next(op for s in job["setups"] for op in s["ops"] if op["name"] == OP_NAME)
        params = json.loads(args.params)
        edit_wall = None
        if params:
            started = time.time()
            edited = call(base, "PATCH", f"/api/jobs/{job_id}/ops/{op['id']}",
                          {"params": params}, rev=job["rev"])
            job = settled(base, job_id, edited["rev"])
            edit_wall = time.time() - started
        if args.restore:
            # Set the overrides in this job's own file and restore it, as an
            # edit of the planned sample job.
            draft = call(base, "GET", f"/api/jobs/{job_id}/file")
            for engine_op in draft["engine"]["operations"]:
                if engine_op.get("name") == OP_NAME:
                    engine_op["overrides"] = {**(engine_op.get("overrides") or {}), **overrides}
            (args.out / "data").mkdir(exist_ok=True)
            (args.out / "data" / f"mold-{args.name}-draft.json").write_text(json.dumps(draft))
            started = time.time()
            restored = call(base, "PUT", f"/api/jobs/{job_id}/file", draft, rev=job["rev"])
            job = settled(base, job_id, restored["rev"])
            edit_wall = time.time() - started
        text = json.dumps(job)
        data = args.out / "data"
        data.mkdir(exist_ok=True)
        (data / f"mold-{args.name}-snapshot.json").write_text(json.dumps(job, indent=1))
        profile = next(m for m in analyse.machines_list(machines)
                       if m.get("id") == job["settings"]["machine"]["profileId"])
        meta = analyse.op_metadata(job)
        setup = next(s for s in job["setups"] if any(o["id"] == op["id"] for o in s["ops"]))
        paths = call(base, "GET", f"/api/jobs/{job_id}/toolpaths?setup={setup['id']}")
        drawn = next((p for p in paths["ops"] if p["id"] == op["id"]), None)
        import gzip
        with gzip.open(data / f"mold-{args.name}-cross-toolpath.json.gz", "wt") as raw:
            json.dump(drawn, raw)
        row = meta[op["id"]]
        view = next(o for s in job["setups"] for o in s["ops"] if o["id"] == op["id"])
        result = {
            "variant": args.name,
            "params": params,
            "env": args.env,
            "status": view.get("status"),
            "enabled": view.get("enabled"),
            "reason": view.get("reason"),
            "errors": view.get("errors"),
            "opSeconds": row["seconds"],
            "timeBreakdown": row["timeBreakdown"],
            "planMs": row["planMs"],
            "initialPlanWallS": round(base_wall, 1),
            "editPlanWallS": None if edit_wall is None else round(edit_wall, 1),
            "jobSeconds": round(sum(s.get("time") or 0 for s in job["setups"]), 1),
            "readiness": {
                "state": job["readiness"].get("state"),
                "blockers": job["readiness"].get("blockers"),
                "noteKinds": sorted({n.get("kind") for n in job["readiness"].get("notes") or []}),
                "notes": len(job["readiness"].get("notes") or []),
            },
            "verification": {k: v for k, v in (job.get("verification") or {}).items() if k != "programs"},
            "opErrorsOrCollisions": view.get("errors"),
            "cutLeftOutInSnapshot": text.count("Cut left out"),
            "params_view": {k: (v or {}).get("value") for k, v in (view.get("params") or {}).items()
                            if k in ("feed", "plunge", "ramp", "stepover", "cutDirection", "linking", "pattern", "passAngle")},
        }
        if drawn is not None:
            measured = analyse.analyse_op(drawn, row, float(profile["rapid"]), float(profile["maxFeed"]))
            result["entries"] = measured["entries"]
            result["fedTravel"] = measured["fedTravel"]
            result["byKind"] = measured["byKind"]
            analyse.render("mold", drawn, measured, args.out / f"mold-cross-{args.name}.png")
            verify = call(base, "GET", f"/api/jobs/{job_id}/verify")
            problems = verify.get("problems") or []
            result["verifyProblems"] = [
                {k: p.get(k) for k in ("kind", "op", "text", "severity")}
                for p in problems if p.get("op") == op["id"] or "collision" in json.dumps(p).lower()
                or "gouge" in json.dumps(p).lower()
            ][:20]
            result["verifyProblemKinds"] = sorted({str(p.get("kind")) for p in problems})
        (args.out / f"mold-{args.name}.json").write_text(json.dumps(result, indent=1))
        print(json.dumps({k: result.get(k) for k in ("variant", "status", "opSeconds", "planMs", "editPlanWallS", "jobSeconds")}))
    finally:
        server.terminate()
        server.wait()


if __name__ == "__main__":
    main()
