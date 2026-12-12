"""Run the lobe rough-and-finish study on Linux, one process per case.

Each JSON line holds the arguments, peak RSS and either an error or the
measurement. A one-line summary per rung goes to stderr: "pass" is the strict
screen (no sampled penetration), "explore" the exploratory ±10 µm screen. The
ladder stops on the screen named by the measurement's "ladder_stop"."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

BASE = ["--continuous", "--mesh", "0.002"]


def cases():
    # The baseline, then one change at a time.
    yield BASE
    yield ["--angles", "0,90,180,270", "--mesh", "0.002"]
    yield ["--angles", "0,120,240", "--mesh", "0.002"]
    yield [*BASE, "--tool", "bm6"]
    yield [*BASE, "--machine", "xyza-table"]
    yield ["--continuous"]
    yield [*BASE, "--tolerance", "0.01"]
    yield [*BASE, "--spacing", "0.1"]


def probe(binary, args):
    # A temporary file avoids pipes filling while wait4 collects peak RSS.
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        proc = subprocess.Popen([binary, "--lobe", *args], stdout=out, stderr=err)
        _, status, usage = os.wait4(proc.pid, 0)
        code = os.waitstatus_to_exitcode(status)
        record = {"args": args, "rss_kib": usage.ru_maxrss, "status": code}
        if code:
            err.seek(0)
            record["error"] = err.read().decode()
        else:
            out.seek(0)
            record["measurement"] = json.load(out)
        return record


def summary(record):
    if "error" in record:
        return [f"{' '.join(record['args'])}: {record['error'].strip()[-300:]}"]
    m = record["measurement"]
    lines = [f"{' '.join(record['args'])}: {m['triangles']} triangles, "
             f"deflection {m['deflection_mm']} mm, tolerance {m['job_tolerance_mm']} mm, "
             f"ladder stops on {m['ladder_stop']}"]
    for rung in m["rungs"]:
        grids = rung.get("grids", [])
        worst = lambda key: max((g[key] for g in grids), default=None)
        keys = ("error_mm", "x_mm", "theta_deg", "finish", "op", "line")
        lows = [{k: g[end][k] for k in keys} for g in grids for end in ("low", "high")]
        refused = rung["refused"]
        explore = rung.get("screens", {}).get("exploratory", {}).get("pass")
        lines.append(" ".join(str(v) for v in [
            " ".join(record["args"]), rung["cusp_request_mm"], f"{rung['plan_ms']:.0f}ms",
            rung.get("error", ""), "pass" if rung.get("pass") else "fail",
            "explore-pass" if explore else "explore-fail",
            worst("max_excess_mm"), worst("max_gouge_mm"), worst("area_over_50um_mm2"),
            worst("uncovered_mm2"), rung.get("machine_s"), rung.get("machine_s_by_role"),
            rung.get("replay_s_by_role"), rung.get("cutting_runs"), record["rss_kib"],
            refused, lows]))
    return lines


if __name__ == "__main__":
    if sys.platform != "linux":
        raise SystemExit("Run on Linux for peak RSS in KiB")
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--no-deps"]))
    example = Path(metadata["target_directory"]) / "quick/examples/saddle"
    chosen = [sys.argv[1:]] if len(sys.argv) > 1 else cases()
    for arguments in chosen:
        record = probe(example, arguments)
        print(json.dumps(record), flush=True)
        for line in summary(record):
            print(line, file=sys.stderr, flush=True)
