#!/usr/bin/env python3
"""Measure fed non-cutting travel in the default sample jobs.

Starts `chipwise-cam serve`, creates each sample job the way the workbench
does (POST /api/jobs {"sample": name}), waits for the plan, then reads the
same /api/jobs/{id}/toolpaths stream the workbench draws. Each motion there
carries its MoveKind ("cut", "lead", "link", "retract", "ramp", "plunge",
"rapid") and its programmed feed.

Usage (from the repository root):
  nix develop git+file://$PWD -c python scratch/feed-returns/analyse.py \
      --bin target/release/chipwise-cam

Writes summary.json, summary.md and PNGs next to this script.
"""

import argparse
import base64
import gzip
import json
import math
import os
import struct
import subprocess
import sys
import tempfile
import time
import urllib.request
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
SAMPLES = ["mold", "bracket", "manifold"]
FED_TRAVEL = {"link", "retract"}  # PreparedIntent::Travel / linker travel
BINS = [(0, 2, "<2"), (2, 10, "2-10"), (10, 30, "10-30"), (30, math.inf, ">30")]


def request(base, method, path, body=None):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(base + path, data=data, method=method)
    if data is not None:
        req.add_header("Content-Type", "application/json")
    with urllib.request.urlopen(req, timeout=1800) as response:
        return json.loads(response.read())


def machines_list(value):
    if isinstance(value, dict):
        if "id" in value and "rapid" in value:
            return [value]
        return [m for v in value.values() for m in machines_list(v)]
    if isinstance(value, list):
        return [m for v in value for m in machines_list(v)]
    return []


def wait_plan(base, job_id):
    while True:
        job = request(base, "GET", f"/api/jobs/{job_id}")
        if (
            job.get("planning") is False
            and (job.get("readiness") or {}).get("state") != "checking"
        ):
            return job
        time.sleep(0.5)


def decode_segments(text):
    raw = base64.b64decode(text)
    return [struct.unpack_from("<6f", raw, k) for k in range(0, len(raw), 24)]


def motions(op):
    """Yield (kind, feed, [(x0,y0,z0,x1,y1,z1), ...]) per planned motion."""
    segments = decode_segments(op["segments"])
    k = 0
    for motion in op["motions"]:
        n = motion["segments"]
        yield motion["move"], motion["feed"], segments[k : k + n]
        k += n


def seg_len(s):
    return math.dist(s[:3], s[3:])


def analyse_op(op, meta, rapid_mm_min, max_feed_mm_min):
    tool_d = meta.get("toolDiameter") or 0.0
    by_kind = defaultdict(lambda: {"length_mm": 0.0, "seconds_at_feed": 0.0, "moves": 0})
    runs = []
    current = None
    for kind, feed, segs in motions(op):
        length = sum(seg_len(s) for s in segs)
        row = by_kind[kind]
        row["length_mm"] += length
        row["moves"] += 1
        seconds = (
            length / rapid_mm_min * 60 if feed is None else length / feed * 60
        )
        row["seconds_at_feed"] += seconds
        if kind in FED_TRAVEL and feed is not None and length > 0:
            if current is None:
                current = {
                    "start": segs[0][:3],
                    "length_mm": 0.0,
                    "xy_mm": 0.0,
                    "seconds": 0.0,
                    "feed": feed,
                    "moves": 0,
                }
            current["length_mm"] += length
            current["xy_mm"] += sum(math.hypot(s[3] - s[0], s[4] - s[1]) for s in segs)
            current["seconds"] += seconds
            current["moves"] += 1
            current["end"] = segs[-1][3:]
            current["chord_mm"] = math.dist(current["start"], current["end"])
        elif length > 0 or kind not in FED_TRAVEL:
            if current is not None:
                runs.append(current)
                current = None
    if current is not None:
        runs.append(current)
    entries = []
    entry = None
    for kind, feed, segs in motions(op):
        length = sum(seg_len(s) for s in segs)
        if kind in ("ramp", "plunge") and feed is not None and length > 0:
            if entry is None:
                entry = {"top": segs[0][2], "length_mm": 0.0, "seconds": 0.0, "xy_span": 0.0}
            entry["length_mm"] += length
            entry["seconds"] += length / feed * 60
            entry["bottom"] = segs[-1][5]
            entry["feed"] = feed
        elif length > 0 and entry is not None:
            entries.append(entry)
            entry = None
    if entry is not None:
        entries.append(entry)
    stock_top = meta.get("stockTop")
    air = [
        e for e in entries
        if stock_top is not None and e["bottom"] >= stock_top - 1e-6
    ]
    hist = {label: 0 for _, _, label in BINS}
    hist_s = {label: 0.0 for _, _, label in BINS}
    for run in runs:
        for lo, hi, label in BINS:
            if lo <= run["length_mm"] < hi:
                hist[label] += 1
                hist_s[label] += run["seconds"]
    returns = [r for r in runs if tool_d and r["length_mm"] > 2 * tool_d]
    fed_len = sum(r["length_mm"] for r in runs)
    fed_s = sum(r["seconds"] for r in runs)
    total_at_feed = sum(row["seconds_at_feed"] for row in by_kind.values())
    return {
        "id": op["id"],
        "name": meta.get("name"),
        "kind": meta.get("kind"),
        "tool": meta.get("tool"),
        "toolDiameter": tool_d,
        "cutFeed": meta.get("feed"),
        "appSeconds": meta.get("seconds"),
        "planMs": meta.get("planMs"),
        "status": meta.get("status"),
        "reason": meta.get("reason"),
        "errors": meta.get("errors"),
        "appTimeBreakdown": meta.get("timeBreakdown"),
        "byKind": {k: {kk: round(vv, 2) for kk, vv in v.items()} for k, v in sorted(by_kind.items())},
        "feedOnlySeconds": round(total_at_feed, 1),
        "entries": {
            "count": len(entries),
            "length_mm": round(sum(e["length_mm"] for e in entries), 1),
            "seconds_at_feed": round(sum(e["seconds"] for e in entries), 1),
            "mean_drop_mm": round(
                sum(e["top"] - e["bottom"] for e in entries) / max(len(entries), 1), 2
            ),
            "mean_length_mm": round(
                sum(e["length_mm"] for e in entries) / max(len(entries), 1), 1
            ),
            "feeds": sorted({e["feed"] for e in entries}),
            "entirely_above_stock_top": len(air),
        },
        "fedTravel": {
            "chord_mm": round(sum(r["chord_mm"] for r in runs), 1),
            "returns_chord_seconds_at_rapid": round(
                sum(r["chord_mm"] for r in returns) / rapid_mm_min * 60, 1
            ),
            "runs": len(runs),
            "length_mm": round(fed_len, 1),
            "seconds_at_feed": round(fed_s, 1),
            "seconds_at_rapid": round(fed_len / rapid_mm_min * 60, 1),
            "seconds_at_max_feed": round(fed_len / max_feed_mm_min * 60, 1),
            "histogram_runs": hist,
            "histogram_seconds": {k: round(v, 1) for k, v in hist_s.items()},
            "returns_over_2D": len(returns),
            "returns_length_mm": round(sum(r["length_mm"] for r in returns), 1),
            "returns_seconds_at_feed": round(sum(r["seconds"] for r in returns), 1),
            "returns_seconds_at_rapid": round(
                sum(r["length_mm"] for r in returns) / rapid_mm_min * 60, 1
            ),
            "longest_mm": round(max((r["length_mm"] for r in runs), default=0), 1),
        },
    }


def op_metadata(snapshot):
    """Per-op name/kind/tool/feed/time from the job snapshot."""
    tools = {tool["id"]: tool for tool in snapshot.get("toolLibrary") or []}
    out = {}
    for setup in snapshot.get("setups") or []:
        for op in setup.get("ops") or []:
            params = op.get("params") or {}
            out[op["id"]] = {
                "n": op.get("n"),
                "name": op.get("name"),
                "kind": op.get("kind"),
                "tool": op.get("toolId"),
                "toolDiameter": (tools.get(op.get("toolId")) or {}).get("diameter"),
                "feed": (params.get("feed") or {}).get("value"),
                "plunge": (params.get("plunge") or {}).get("value"),
                "seconds": round(op.get("time") or 0, 1),
                "timeBreakdown": op.get("timeBreakdown"),
                "setup": setup["id"],
                "stockTop": setup["stockBounds"]["max"][2],
                "planMs": (op.get("planning") or {}).get("timeMs"),
                "status": op.get("status"),
                "enabled": op.get("enabled"),
                "reason": op.get("reason"),
                "errors": op.get("errors"),
            }
    return out


def render(sample, op, result, out):
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    from matplotlib.collections import LineCollection

    groups = {"cut": [], "fed": [], "rapid": [], "other": []}
    for kind, feed, segs in motions(op):
        lines = [((s[0], s[1]), (s[3], s[4])) for s in segs]
        if kind == "rapid" or feed is None:
            groups["rapid"].extend(lines)
        elif kind in FED_TRAVEL:
            groups["fed"].extend(lines)
        elif kind == "cut":
            groups["cut"].extend(lines)
        else:
            groups["other"].extend(lines)
    fig, ax = plt.subplots(figsize=(9, 9), dpi=110)
    style = {
        "cut": dict(colors="#9a9a9a", linewidths=0.4, zorder=1),
        "other": dict(colors="#d9a400", linewidths=0.6, zorder=2),
        "rapid": dict(colors="#2b6cff", linewidths=0.4, linestyles="dashed", zorder=3),
        "fed": dict(colors="#ff1a1a", linewidths=1.1, zorder=4),
    }
    for key in ["cut", "other", "rapid", "fed"]:
        if groups[key]:
            ax.add_collection(LineCollection(groups[key], **style[key]))
    ax.autoscale()
    ax.set_aspect("equal")
    ft = result["fedTravel"]
    ax.set_title(
        f"{sample}: {result['name']} ({result['kind']}, D{result['toolDiameter']})\n"
        f"fed link/retract: {ft['runs']} runs, {ft['length_mm']:.0f} mm, "
        f"{ft['seconds_at_feed']:.0f} s at feed vs {ft['seconds_at_rapid']:.0f} s at rapid\n"
        "grey cut · yellow lead/ramp/plunge · red fed link/retract · blue dashed rapid",
        fontsize=9,
    )
    fig.tight_layout()
    fig.savefig(out)
    plt.close(fig)


def main():
    global HERE
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin", default="target/release/chipwise-cam")
    parser.add_argument("--port", type=int, default=8791)
    parser.add_argument("--samples", nargs="*", default=SAMPLES)
    parser.add_argument("--out", type=Path, default=HERE)
    args = parser.parse_args()
    HERE = args.out
    HERE.mkdir(parents=True, exist_ok=True)
    workspace = tempfile.mkdtemp(prefix="feed-returns-")
    server = subprocess.Popen(
        [args.bin, "serve", "--port", str(args.port), "--workspace", str(workspace),
         "--event-log-dir", "off"],
        stdout=subprocess.DEVNULL,
    )
    base = f"http://127.0.0.1:{args.port}"
    try:
        for _ in range(100):
            if server.poll() is not None:
                sys.exit(f"chipwise-cam serve exited ({server.returncode}); is port {args.port} taken?")
            try:
                machines = request(base, "GET", "/api/machines")
                break
            except OSError:
                time.sleep(0.2)
        summary = {}
        for sample in args.samples:
            created = request(base, "POST", "/api/jobs", {"sample": sample})
            job_id = created.get("jobId") or created["job"]["jobId"]
            snapshot = wait_plan(base, job_id)
            (HERE / "data").mkdir(exist_ok=True)
            (HERE / "data" / f"{sample}-snapshot.json").write_text(json.dumps(snapshot, indent=1))
            profile_id = snapshot["settings"]["machine"]["profileId"]
            profile = next(m for m in machines_list(machines) if m.get("id") == profile_id)
            rapid, max_feed = float(profile["rapid"]), float(profile["maxFeed"])
            (HERE / "data" / f"{sample}-job.json").write_text(
                json.dumps(request(base, "GET", f"/api/jobs/{job_id}/file"))
            )
            meta = op_metadata(snapshot)
            results = []
            for setup in snapshot.get("setups") or [{"id": None}]:
                query = f"?setup={setup['id']}" if setup.get("id") else ""
                paths = request(base, "GET", f"/api/jobs/{job_id}/toolpaths{query}")
                with gzip.open(HERE / "data" / f"{sample}-{setup.get('id')}-toolpaths.json.gz", "wt") as raw:
                    json.dump(paths, raw)
                for op in paths["ops"]:
                    result = analyse_op(op, meta.get(op["id"], {}), rapid, max_feed)
                    result["setup"] = setup.get("id")
                    results.append(result)
                    if sample != "mold" and "roughing" not in op["id"]:
                        continue
                    png = HERE / f"{sample}-{len(results):02d}-{op['id']}.png"
                    render(sample, op, result, png)
            summary[sample] = {
                "setupSeconds": {s["id"]: round(s.get("time") or 0, 1) for s in snapshot["setups"]},
                "jobSeconds": round(sum(s.get("time") or 0 for s in snapshot["setups"]), 1),
                "readiness": {
                    "state": snapshot["readiness"].get("state"),
                    "blockers": snapshot["readiness"].get("blockers"),
                    "noteKinds": sorted({n.get("kind") for n in snapshot["readiness"].get("notes") or []}),
                    "notes": len(snapshot["readiness"].get("notes") or []),
                },
                "verification": {k: v for k, v in (snapshot.get("verification") or {}).items() if k != "programs"},
                "rapid_mm_min": rapid,
                "max_feed_mm_min": max_feed,
                "ops": results,
            }
        (HERE / "summary.json").write_text(json.dumps(summary, indent=1))
        write_markdown(summary)
    finally:
        server.terminate()
        server.wait()


def write_markdown(summary):
    lines = ["# Fed non-cutting travel in the default sample jobs", ""]
    for sample, data in summary.items():
        lines += [
            f"## {sample}",
            "",
            f"Machine rapid {data['rapid_mm_min']:.0f} mm/min, max feed {data['max_feed_mm_min']:.0f} mm/min.",
            "",
            "| # | op | kind | D | app s | app linking s | app ramps s | fed link/retract runs | <2 / 2-10 / 10-30 / >30 mm | fed mm | s at feed | s at rapid | returns >2D (n / s at feed / chord s at rapid) | ramp+plunge entries (n, mm, s, mean drop) |",
            "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|",
        ]
        for k, op in enumerate(data["ops"], 1):
            ft = op["fedTravel"]
            hist = " / ".join(str(v) for v in ft["histogram_runs"].values())
            tb = op["appTimeBreakdown"] or {}
            en = op["entries"]
            lines.append(
                f"| {k} | {op['name']} | {op['kind']} | {op['toolDiameter']} | {op['appSeconds']} "
                f"| {tb.get('linking')} | {tb.get('ramps')} "
                f"| {ft['runs']} | {hist} | {ft['length_mm']:.0f} | {ft['seconds_at_feed']:.0f} "
                f"| {ft['seconds_at_rapid']:.0f} | {ft['returns_over_2D']} / {ft['returns_seconds_at_feed']:.0f} / {ft['returns_chord_seconds_at_rapid']:.0f} "
                f"| {en['count']}, {en['length_mm']:.0f}, {en['seconds_at_feed']:.0f}, {en['mean_drop_mm']} |"
            )
        lines.append("")
    (HERE / "summary.md").write_text("\n".join(lines))


if __name__ == "__main__":
    main()
