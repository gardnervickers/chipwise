#!/usr/bin/env python3
"""Run paired base/candidate CSV producers, validate, and hand off to bench_compare.py.

Each round runs both producers back to back (AB on odd rounds, BA on even) so the
pair shares comparable conditions. Every run must exit 0 within --timeout and emit
a strictly well-formed CSV with exactly --expected-rows data rows (all rows, before
any --where/--base/--cand selection) and the key and metric columns. Anything
else fails closed (exit 2) before the comparator is consulted. Per-row semantics
(duplicate keys, missing or invalid metric values, selection) and the verdict belong
to the sibling bench_compare.py (0 OK, 1 regression/disqualified, 2 invalid).

Producer argv is given as a JSON array (no shell). The tokens {round} and {side}
in argv elements are substituted and BENCH_ROUND and BENCH_SIDE are set in the env.
If the producer CSV already has the --round column it is never overwritten and
every value must equal the round ID.
"""
import argparse
import csv
import datetime
import io
import json
import math
import os
import re
import subprocess
import sys
import time
from pathlib import Path

COMPARATOR = Path(__file__).resolve().parent / "bench_compare.py"
SIDES = ("base", "cand")
WALL_COL = "bench_wall_s"
SAFE_PREFIX = re.compile(r"[A-Za-z][A-Za-z0-9_-]{0,31}")
SAFE_COL = re.compile(r"[^,\r\n\"]{1,128}")
VERDICTS = {0: "OK", 1: "REGRESSION", 2: "INVALID (comparator)"}


class RunError(Exception):
    pass


def short(s, n=160):
    s = str(s).replace("\n", " ").replace("\r", " ")
    return s if len(s) <= n else s[:n] + "..."


def parse_args(argv):
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0], allow_abbrev=False)
    p.add_argument("--base-cmd", required=True, help="JSON argv array for the base producer")
    p.add_argument("--cand-cmd", required=True, help="JSON argv array for the candidate producer")
    p.add_argument("--rounds", type=int, required=True, help="paired rounds (>=1)")
    p.add_argument("--expected-rows", type=int, required=True,
                   help="exact data rows each run must emit (completion evidence)")
    p.add_argument("--key", required=True, help="comma-separated key columns")
    p.add_argument("--metric", required=True, action="append", help="[NAME=]COL[+COL...] (once)")
    p.add_argument("--round", dest="round_col", default="round", help="round column name")
    p.add_argument("--round-prefix", default="r", help="round IDs are PREFIX1..PREFIXN")
    p.add_argument("--timeout", type=float, default=600.0, help="seconds per producer run")
    p.add_argument("--compare-timeout", type=float, default=600.0)
    p.add_argument("--out", required=True, help="fresh evidence directory (must not exist)")
    for f in ("--base", "--cand", "--where", "--require"):
        p.add_argument(f, action="append", default=[], dest="fwd_" + f[2:])
    for f in ("--same", "--no-increase", "--tolerance", "--floor", "--top"):
        p.add_argument(f, action="append", default=[], dest="fwd_" + f[2:].replace("-", "_"))
    a = p.parse_args(argv)
    for f in ("same", "no_increase", "tolerance", "floor", "top"):
        if len(getattr(a, "fwd_" + f)) > 1:
            p.error(f"--{f.replace('_', '-')} may be given only once")
    if len(a.metric) > 1:
        p.error("--metric may be given only once (combine columns with +)")
    a.metric = a.metric[0]
    for side in SIDES:
        try:
            cmd = json.loads(getattr(a, side + "_cmd"))
        except json.JSONDecodeError:
            p.error(f"--{side}-cmd is not JSON")
        if not (isinstance(cmd, list) and cmd and all(isinstance(x, str) and x for x in cmd)):
            p.error(f"--{side}-cmd must be a non-empty JSON array of non-empty strings")
        setattr(a, side + "_argv", cmd)
    if a.rounds < 1 or a.expected_rows < 1:
        p.error("--rounds and --expected-rows must be >= 1")
    for name in ("timeout", "compare_timeout"):
        v = getattr(a, name)
        if not (math.isfinite(v) and v > 0):
            p.error(f"--{name.replace('_', '-')} must be a finite number > 0")
    if not SAFE_PREFIX.fullmatch(a.round_prefix):
        p.error("--round-prefix must match [A-Za-z][A-Za-z0-9_-]{0,31}")
    a.keys = [k.strip() for k in a.key.split(",")]
    cols = a.metric.split("=", 1)[1] if "=" in a.metric else a.metric
    a.metric_cols = [c.strip() for c in cols.split("+")]
    named = a.keys + a.metric_cols + [a.round_col]
    if not all(SAFE_COL.fullmatch(c) and c == c.strip() for c in named):
        p.error("--key, --metric and --round need non-empty column names")
    if WALL_COL in named:
        p.error(f"{WALL_COL} is reserved for the runner timing column")
    if a.round_col in a.keys + a.metric_cols:
        p.error("--round column must not also be a key or metric column")
    return a


def fwd_flags(a):
    out = []
    for f in ("base", "cand", "where", "require", "same", "no_increase", "tolerance", "floor", "top"):
        for v in getattr(a, "fwd_" + f):
            out += ["--" + f.replace("_", "-"), v]
    return out


def validate_csv(text, a, round_id):
    """Return (header, rows, round_preexisting) or raise RunError with a short diagnosis."""
    if not text.strip():
        raise RunError("empty stdout (no CSV)")
    if not text.endswith("\n"):
        raise RunError("stdout does not end with newline (truncated?)")
    try:
        rows = list(csv.reader(io.StringIO(text, newline=""), strict=True))
    except csv.Error as e:
        raise RunError(f"malformed CSV: {short(e)}")
    rows = [r for r in rows if r]
    header, data = rows[0], rows[1:]
    if len(set(header)) != len(header) or any(not h.strip() for h in header):
        raise RunError("bad header (blank or duplicate column names)")
    if WALL_COL in header:
        raise RunError(f"producer column {WALL_COL} collides with the runner timing column")
    missing = [c for c in a.keys + a.metric_cols if c not in header]
    if missing:
        raise RunError(f"missing columns {short(missing)}")
    for i, r in enumerate(data, 2):
        if len(r) != len(header):
            raise RunError(f"record {i}: {len(r)} fields, header has {len(header)} (truncated/ragged)")
    if len(data) != a.expected_rows:
        raise RunError(f"{len(data)} data rows, expected exactly {a.expected_rows} (incomplete/extra)")
    pre = a.round_col in header
    if pre:
        ri = header.index(a.round_col)
        bad = sum(1 for r in data if r[ri] != round_id)
        if bad:
            raise RunError(f"preexisting round column {a.round_col} has {bad} rows not equal to "
                           f"{round_id} (pass {{round}} or use $BENCH_ROUND)")
    return header, data, pre


def run_one(a, side, round_id, raw_dir, order_index):
    argv = [x.replace("{round}", round_id).replace("{side}", side) for x in getattr(a, side + "_argv")]
    stem = raw_dir / f"{order_index:03d}-{round_id}-{side}"
    env = dict(os.environ, BENCH_ROUND=round_id, BENCH_SIDE=side)
    meta = {"order": order_index, "round": round_id, "side": side, "argv": argv,
            "stdout": str(stem) + ".stdout.csv", "stderr": str(stem) + ".stderr.log",
            "started": datetime.datetime.now(datetime.timezone.utc).isoformat()}
    t0 = time.perf_counter()
    try:
        with open(meta["stdout"], "xb") as out, open(meta["stderr"], "xb") as err:
            proc = subprocess.run(argv, stdin=subprocess.DEVNULL, stdout=out, stderr=err,
                                  env=env, timeout=a.timeout)
        meta["returncode"] = proc.returncode
    except subprocess.TimeoutExpired:
        meta["returncode"] = None
        meta["error"] = f"timeout after {a.timeout}s"
    except OSError as e:
        meta["returncode"] = None
        meta["error"] = f"cannot start producer ({type(e).__name__}, errno {e.errno})"
    meta["wall_s"] = time.perf_counter() - t0
    if "error" not in meta and meta["returncode"] != 0:
        meta["error"] = f"nonzero exit {meta['returncode']}"
    parsed = None
    if "error" not in meta:
        try:
            parsed = validate_csv(Path(meta["stdout"]).read_bytes().decode("utf-8"), a, round_id)
        except UnicodeDecodeError:
            meta["error"] = "invalid output: stdout is not UTF-8"
        except RunError as e:
            meta["error"] = f"invalid output: {e}"
    return meta, parsed


def write_aggregate(path, a, parts):
    header0 = None
    with open(path, "x", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        for round_id, (header, data, pre), wall in parts:
            if header0 is None:
                header0 = header
                w.writerow(header + ([] if pre else [a.round_col]) + [WALL_COL])
            elif header != header0:
                raise RunError(f"{path.name}: header changed between rounds")
            for r in data:
                w.writerow(r + ([] if pre else [round_id]) + [f"{wall:.6f}"])


def run_comparator(a, out, paths, manifest):
    """Return (exit code, verdict, errors). Never echoes comparator output."""
    if not COMPARATOR.is_file():
        return 2, None, ["comparator not found next to bench_run.py"]
    jpath = out / "compare.json"
    paths["compare_json"] = str(jpath)
    cmd = [sys.executable, str(COMPARATOR), paths["base_csv"], paths["cand_csv"],
           "--key", ",".join(a.keys), "--metric", a.metric, "--round", a.round_col,
           "--repeats", str(a.rounds), "--json", str(jpath)] + fwd_flags(a)
    manifest["compare_argv"] = cmd
    try:
        with open(out / "compare.stdout.log", "xb") as o, open(out / "compare.stderr.log", "xb") as e:
            rc = subprocess.run(cmd, stdin=subprocess.DEVNULL, stdout=o, stderr=e,
                                timeout=a.compare_timeout).returncode
    except subprocess.TimeoutExpired:
        return 2, None, [f"comparator timeout after {a.compare_timeout}s"]
    except OSError as e:
        return 2, None, [f"cannot start comparator ({type(e).__name__})"]
    manifest["compare_returncode"] = rc
    see = "see compare.stderr.log"
    if rc not in VERDICTS:
        return 2, None, [f"comparator exited {rc} (unexpected code), {see}"]
    if not jpath.is_file():
        return 2, None, [f"comparator exited {rc} without writing JSON, {see}"]
    try:
        doc = json.loads(jpath.read_text(encoding="utf-8"))
    except (ValueError, UnicodeDecodeError):
        return 2, None, [f"comparator JSON unreadable, {see}"]
    jexit = doc.get("exit") if isinstance(doc, dict) else None
    if type(jexit) is not int or jexit != rc:
        return 2, None, [f"comparator JSON exit does not match process exit {rc}"]
    with (out / "compare.stdout.log").open(encoding="utf-8", errors="replace") as log:
        for line in log:
            if line.startswith("cases "):
                manifest["comparison"] = line.strip()[:400]
                break
    return rc, VERDICTS[rc], []


def main(argv=None):
    a = parse_args(sys.argv[1:] if argv is None else argv)
    out = Path(a.out)
    try:
        out.mkdir(parents=True, exist_ok=False)
    except FileExistsError:
        print("bench_run: refusing to clobber existing --out directory", file=sys.stderr)
        return 2
    raw = out / "raw"
    raw.mkdir()
    round_ids = [f"{a.round_prefix}{i}" for i in range(1, a.rounds + 1)]
    manifest = {"argv": sys.argv if argv is None else argv, "python": sys.executable,
                "comparator": str(COMPARATOR), "round_ids": round_ids, "runs": [],
                "expected_rows": a.expected_rows, "round_col": a.round_col}
    parts = {s: [] for s in SIDES}
    errors = []
    for i, rid in enumerate(round_ids):
        pair = "AB" if i % 2 == 0 else "BA"
        for side in SIDES if pair == "AB" else SIDES[::-1]:
            meta, parsed = run_one(a, side, rid, raw, len(manifest["runs"]) + 1)
            meta["pair_order"] = pair
            manifest["runs"].append(meta)
            if "error" in meta:
                errors.append(f"{rid}/{side}: {meta['error']} (stderr in {Path(meta['stderr']).name})")
            else:
                parts[side].append((rid, parsed, meta["wall_s"]))
        if errors:
            break  # fail closed: an incomplete pair cannot be compared
    code, verdict = 2, None
    paths = {"evidence": str(out), "manifest": str(out / "manifest.json")}
    if not errors:
        try:
            for s in SIDES:
                paths[s + "_csv"] = str(out / f"{s}.csv")
                write_aggregate(Path(paths[s + "_csv"]), a, parts[s])
        except RunError as e:
            errors.append(str(e))
    if not errors:
        code, verdict, cerr = run_comparator(a, out, paths, manifest)
        errors += cerr
    verdict = verdict or "INVALID"
    manifest.update(verdict=verdict, exit_code=code, errors=errors, paths=paths)
    with open(out / "manifest.json", "x") as f:
        json.dump(manifest, f, indent=2)
    lines = [f"verdict: {verdict} (exit {code})", f"runs: {len(manifest['runs'])}/{2 * a.rounds}"]
    if "comparison" in manifest:
        lines.append(manifest["comparison"])
    lines += [f"{k}: {v}" for k, v in paths.items()] + [f"error: {e}" for e in errors]
    with open(out / "summary.txt", "x") as f:
        f.write("\n".join(lines) + "\n")
    print("\n".join(lines), file=sys.stderr if code else sys.stdout)
    return code


if __name__ == "__main__":
    sys.exit(main())
