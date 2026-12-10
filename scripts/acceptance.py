#!/usr/bin/env python3
"""Run camcheck and review deterministic acceptance metrics against tracked baselines."""

import argparse
from contextlib import contextmanager
from dataclasses import asdict, dataclass
import fcntl
import json
import math
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
METRICS = ROOT / "cam/acceptance/metrics"
TIERS = ("fast", "full")
MISSING = object()
NAMED_LISTS = {"gates", "failed_gates", "mutations", "transforms"}
LABELS = {"gates": "gate", "failed_gates": "failed gate", "mutations": "mutation",
          "transforms": "transform", "per_operation": "operation", "faces": "face set",
          "cusp_height_mm": "face set"}
PERF_COUNTS = {"point_count", "sweep_move_count", "report_bytes"}


def read_json(path):
    return json.loads(path.read_text())


def write_bytes(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as stream:
        temp = Path(stream.name)
        try:
            stream.write(data)
            stream.close()
            temp.replace(path)
        finally:
            temp.unlink(missing_ok=True)


def write_json(path, value):
    write_bytes(path, (json.dumps(value, indent=2, allow_nan=False) + "\n").encode())


def case_path(case_id, suffix):
    if not all(re.fullmatch(r"[A-Za-z0-9_-][A-Za-z0-9_.-]*", part)
               for part in case_id.split("/")):
        raise ValueError(f"Invalid case ID {case_id!r}")
    return Path(f"{case_id}.{suffix}.json")


def strategy(registry, case_id):
    key = registry.get(case_id)
    if key is None:
        raise ValueError(f"Unregistered case {case_id!r}. Add it to {METRICS / 'strategies.json'}.")
    if not isinstance(key, str) or not re.fullmatch(r"[a-z][a-z0-9_-]*", key):
        raise ValueError(f"Invalid strategy key {key!r} for {case_id!r}")
    return key


def baseline_path(registry, case_id, tier):
    return METRICS / strategy(registry, case_id) / case_path(case_id, tier)


def build_cli():
    env = dict(os.environ)
    env.setdefault("CARGO_BUILD_JOBS", str(max(1, (os.cpu_count() or 1) // 2)))
    print(f"Building camcheck (ci profile) with {env['CARGO_BUILD_JOBS']} Cargo jobs", flush=True)
    result = subprocess.run(
        ["cargo", "build", "--locked", "--profile", "ci", "-p", "chipwise-camcheck",
         "--bin", "chipwise-camcheck", "--message-format=json"],
        cwd=ROOT, env=env, stdout=subprocess.PIPE, text=True,
    )
    executable = None
    for line in result.stdout.splitlines():
        message = json.loads(line)
        if message.get("reason") == "compiler-message":
            rendered = message["message"].get("rendered")
            if rendered:
                print(rendered, end="", file=sys.stderr)
        if (message.get("reason") == "compiler-artifact" and message.get("executable")
                and message["target"]["name"] == "chipwise-camcheck"):
            executable = Path(message["executable"])
    result.check_returncode()
    if executable is None:
        raise ValueError("Cargo did not report the camcheck executable")
    return executable


def machine():
    return {"host": platform.node(), "os": sys.platform, "arch": platform.machine()}


@contextmanager
def output_lock(out):
    out.mkdir(parents=True, exist_ok=True)
    with (out / ".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def summarize_regions(regions):
    """Reduce per-region diagnostics to stable totals.

    The full region list (hundreds of witnesses per case) stays in the camcheck
    report for diagnosis. Tracking every witness made baselines megabytes large
    and sensitive to how the simulator splits one leftover area into regions.
    """
    return {
        "count": len(regions),
        "gouge_count": sum(1 for region in regions if region.get("gouge")),
        "max_mm": max((region.get("max_mm") or 0 for region in regions), default=0),
        "volume_mm3": round(sum(region.get("volume_mm3") or 0 for region in regions), 6),
    }


def tracked(value):
    """Project a camcheck baseline report onto the fields the baseline tracks.

    `regions` stays as an empty list so the file still decodes as a camcheck
    `CaseReport` for the Lab. Its totals move to `region_summary`.
    """
    if isinstance(value, dict):
        result = {}
        for key, item in value.items():
            if key == "regions" and isinstance(item, list):
                result["regions"] = []
                result["region_summary"] = summarize_regions(item)
            else:
                result[key] = tracked(item)
        return result
    if isinstance(value, list):
        return [tracked(item) for item in value]
    return value


def tracked_bytes(raw):
    return (json.dumps(tracked(json.loads(raw)), indent=2, allow_nan=False) + "\n").encode()


def run(tier, selected, out, registry):
    # Invalidate the previous result before any work that can fail. Publish the manifest last.
    (out / "run.json").unlink(missing_ok=True)
    cli = build_cli()
    available = subprocess.check_output([cli, "list"], cwd=ROOT, text=True)
    cases = [line.split("\t", 1)[0] for line in available.splitlines()]
    unknown = sorted(set(selected) - set(cases))
    if unknown:
        raise ValueError(f"Unknown camcheck cases: {', '.join(unknown)}")
    for case_id in selected or cases:
        baseline_path(registry, case_id, tier)

    with tempfile.TemporaryDirectory(prefix=".camcheck-", dir=out) as staging:
        stage = Path(staging)
        # Each case's Lab files are written from this run's report and
        # checked as part of it; they are not kept.
        command = [cli, "run", "--baseline", "--tier", tier, "--out", stage,
                   "--lab", stage / "lab"]
        for case_id in selected:
            command.extend(("--case", case_id))
        started = time.monotonic()
        with subprocess.Popen(command, cwd=ROOT, stdout=subprocess.DEVNULL) as process:
            _, status, usage = os.wait4(process.pid, 0)
            process.returncode = os.waitstatus_to_exitcode(status)
        if not (stage / "summary.json").is_file():
            raise ValueError(f"camcheck exited {process.returncode} before writing its summary")
        # Darwin reports bytes. Linux reports KiB.
        peak_rss = usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
        timing = {"tier": tier, "machine": machine(), "elapsed_s": time.monotonic() - started,
                  "peak_rss_bytes": peak_rss, "cases": read_json(stage / "timings.json")}
        summary = read_json(stage / "summary.json")
        entries = {}
        for entry in summary["cases"]:
            case_id = entry["case_id"]
            report_name = case_path(case_id, tier)
            if entry["report"] is not None:
                raw = (stage / entry["report"]).read_bytes()
                write_bytes(out / f"{report_name}.raw", raw)
                write_bytes(out / report_name, tracked_bytes(raw))
            entries[case_id] = {"report": entry["report"] is not None, "error": entry["error"]}
            status = "PASS" if entry["passed"] else "FAIL"
            print(f"{status} {case_id}" + (f" — {entry['error']}" if entry["error"] else ""))
        passed = process.returncode == 0 and summary["passed"]
        write_json(out / "timings.json", timing)
        write_json(out / "run.json", {"tier": tier, "selected": selected, "passed": passed,
                                     "cases": entries})
    print(f"{tier} evidence and advisory timings: {out}")
    return int(not passed)


def load_reports(registry, tier, out, selected):
    manifest = read_json(out / "run.json")
    if manifest["tier"] != tier:
        raise ValueError(f"{out} contains a {manifest['tier']} run, expected {tier}")
    run_cases = manifest["cases"]
    if set(selected) - run_cases.keys():
        raise ValueError("Requested cases are missing from the run. Run them before comparing.")
    scope = set(selected or manifest["selected"]) or None
    old, new = {}, {}
    suffix = f".{tier}.json"
    for path in sorted(METRICS.rglob(f"*{suffix}")):
        relative = path.relative_to(METRICS)
        case_id = Path(*relative.parts[1:]).as_posix().removesuffix(suffix)
        if scope is None or case_id in scope:
            if path != baseline_path(registry, case_id, tier):
                raise ValueError(f"Baseline {path} is filed under the wrong strategy")
            old[case_id] = load_report(path, case_id, tier)
    for case_id, entry in run_cases.items():
        if scope is None or case_id in scope:
            baseline_path(registry, case_id, tier)
            if entry["report"]:
                new[case_id] = load_report(out / case_path(case_id, tier), case_id, tier)
    return old, new, manifest["passed"]


def load_report(path, case_id, tier):
    raw = path.read_bytes()
    report = json.loads(raw)
    if report["case_id"] != case_id or report["tier"] != tier or "timing" in report:
        raise ValueError(f"Wrong case, tier or unexpected wall timing in {path}")
    return report, raw


def numeric(value):
    return type(value) in (int, float)


def metric_kind(path, record, old, new):
    field = next((part for part in reversed(path) if isinstance(part, str)), "")
    if field in PERF_COUNTS:
        return "growth"
    if field in {"value", "limit"}:
        context = path[-2] if len(path) > 1 and isinstance(path[-2], str) else field
        field = record.get("metric", context)
    if field == "spacing_mm" and len(path) == 1:
        return "exact"
    for suffix, kind in (("_mm3", "mm3"), ("_mm", "mm"), ("_s", "s"), ("_deg", "deg"),
                         ("_fraction", "fraction")):
        if field.endswith(suffix):
            return kind
    if field == "rotary_rate_max":
        return "deg"
    if field == "coverage":
        return "fraction"
    if field.endswith(("_count", "_verdicts")) or type(old) is type(new) is int:
        return "exact"
    return "float"


def pointer(path):
    return "/" + "/".join(str(part).replace("~", "~0").replace("/", "~1") for part in path)


@dataclass
class Change:
    case: str
    path: str
    kind: str
    old: object
    new: object
    delta: float | None = None
    band: float | None = None
    verdict: str = "FAIL"
    detail: str = ""


def number_change(case_id, path, record, old, new, spacing, bands):
    field = pointer(path)
    kind = metric_kind(path, record, old, new)
    override = bands["case_overrides"].get(case_id, {}).get(field, {})
    rule = bands["defaults"][kind] | override
    delta = new - old
    if "factor" in rule:
        # Growth limits are one-sided. A decrease always passes.
        band = abs(old) * (rule["factor"] - 1)
        failed = delta > 0 and delta >= band
        detail = f"increase to {rule['factor']:g}× baseline"
    else:
        band = max(rule.get("absolute", 0), rule.get("relative", 0) * abs(old),
                   rule.get("spacing", 0) * spacing)
        failed = abs(delta) > band and not math.isclose(abs(delta), band, rel_tol=1e-10)
        detail = kind
    return Change(case_id, field, "metric", old, new, delta, band,
                  "FAIL" if failed else "PASS", override.get("reason", detail))


def compare(case_id, old, new, bands, spacing, path=(), record=None):
    if old is MISSING or new is MISSING:
        kind = LABELS.get(path[-2], "field") if len(path) > 1 else "field"
        if "unexpected_passes" in path:
            kind = "unexpected mutation pass"
        yield Change(case_id, pointer(path), f"{kind} {'added' if old is MISSING else 'removed'}",
                     None if old is MISSING else old, None if new is MISSING else new)
    elif isinstance(old, dict) and isinstance(new, dict):
        for key in sorted(old.keys() | new.keys()):
            yield from compare(case_id, old.get(key, MISSING), new.get(key, MISSING),
                               bands, spacing, (*path, key), new)
    elif isinstance(old, list) and isinstance(new, list):
        if path and path[-1] in NAMED_LISTS:
            yield from compare(case_id, {row["name"]: row for row in old},
                               {row["name"]: row for row in new}, bands, spacing, path)
        else:
            for index in range(max(len(old), len(new))):
                yield from compare(case_id, old[index] if index < len(old) else MISSING,
                                   new[index] if index < len(new) else MISSING,
                                   bands, spacing, (*path, index), record)
    elif numeric(old) and numeric(new):
        if old != new:
            yield number_change(case_id, path, record or {}, old, new, spacing, bands)
    elif type(old) is not type(new) or old != new:
        if "mutations" in path:
            kind = "mutation outcome changed" if path[-1] in {
                "passed", "gate_failed", "location_matched", "error"
            } or "unexpected_passes" in path else "mutation evidence changed"
        elif path[-1] == "pass" and ("gates" in path or "failed_gates" in path):
            kind = "gate verdict flipped"
        else:
            kind = "value changed"
        yield Change(case_id, pointer(path), kind, old, new)


def perf_rows(out, tier, reference_path, selected):
    path = out / "timings.json"
    timing = read_json(path)
    reference = read_json(reference_path) if reference_path else None
    if reference and (timing["machine"] != reference["machine"] or tier != reference["tier"]):
        raise ValueError("Performance reference must come from the same machine and tier")

    def measurement(case_id, key, old, new):
        delta = new - old if numeric(old) and numeric(new) else None
        verdict = "ADVISORY"
        if delta is not None:
            verdict = "FAIL" if delta > 0 and new >= 2 * old else "PASS"
        return Change(case_id, f"/timing/{key}", "performance", old, new, delta, old,
                      verdict, "2× wall time or peak RSS")

    # Whole-process time and peak only compare like-for-like CLI invocations.
    aggregate = reference if reference and timing["cases"].keys() == reference["cases"].keys() else {}
    for key in ("elapsed_s", "peak_rss_bytes"):
        yield measurement("run", key, aggregate.get(key), timing.get(key))
    for case_id, values in sorted(timing["cases"].items()):
        if selected and case_id not in selected:
            continue
        previous = reference["cases"].get(case_id, {}) if reference else {}
        for key, value in sorted(values.items()):
            if value is not None:
                yield measurement(case_id, key, previous.get(key), value)


def display(value):
    if value is None:
        return "—"
    if isinstance(value, (dict, list)):
        return f"{type(value).__name__} ({len(value)} entries)"
    return json.dumps(value, ensure_ascii=False)


def report(out, tier, changes):
    failed = sum(change.verdict == "FAIL" for change in changes)
    summary = f"{tier} acceptance diff: {failed} failing changes"
    lines = [f"# {summary}", ""]
    if changes:
        lines += ["| Case | Path | Change | Old | New | Delta | Band | Verdict | Detail |",
                  "| --- | --- | --- | ---: | ---: | ---: | ---: | --- | --- |"]
    for change in changes:
        delta = f"{change.delta:.10g}" if change.delta is not None else "—"
        band = f"{change.band:.10g}" if change.band is not None else "—"
        columns = [change.case, change.path, change.kind, display(change.old), display(change.new),
                   delta, band, change.verdict, change.detail]
        lines.append("| " + " | ".join(str(cell).replace("|", r"\|").replace("\n", " ")
                                       for cell in columns) + " |")
    markdown = "\n".join(lines) + "\n"
    write_bytes(out / "diff.md", markdown.encode())
    write_json(out / "diff.json", {"tier": tier, "passed": not failed,
                                  "changes": [asdict(change) for change in changes]})
    print(markdown, end="")
    print(f"Reports: {out / 'diff.md'} and {out / 'diff.json'}")
    return failed


def diff(tier, selected, out, registry, update, reference_path):
    old, new, passed = load_reports(registry, tier, out, selected)
    bands = read_json(METRICS / "bands.json")
    bands["case_overrides"] = {
        case_id: {path: rule for path, rule in rules.items() if rule.get("tier", tier) == tier}
        for case_id, rules in bands["case_overrides"].items()
    }
    changes = []
    for case_id in sorted(old.keys() | new.keys()):
        if case_id not in old or case_id not in new:
            kind = "case added" if case_id in new else "case removed"
            changes.append(Change(case_id, "/", kind, case_id if case_id in old else None,
                                  case_id if case_id in new else None))
            continue
        before, before_bytes = old[case_id]
        after, after_bytes = new[case_id]
        spacing = before["spacing_mm"]
        changes.extend(compare(case_id, before, after, bands, spacing))
        if len(before_bytes) != len(after_bytes):
            changes.append(number_change(case_id, ("report_bytes",), {}, len(before_bytes),
                                         len(after_bytes), spacing, bands))
    if not passed:
        changes.append(Change("run", "/passed", "camcheck run failed", True, False))
    if (out / "timings.json").exists() or reference_path:
        changes.extend(perf_rows(out, tier, reference_path, selected))
    failures = report(out, tier, changes)
    if update:
        if not passed:
            raise ValueError("Baseline update requires a passing camcheck run")
        for case_id in sorted(old.keys() - new.keys()):
            baseline_path(registry, case_id, tier).unlink()
        for case_id, (_, raw) in sorted(new.items()):
            path = baseline_path(registry, case_id, tier)
            if case_id not in old or old[case_id][1] != raw:
                write_bytes(path, raw)
                print(f"Updated {path}")
        return 0
    return int(bool(failures))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for command in ("run", "diff", "update"):
        sub = commands.add_parser(command)
        sub.add_argument("--tier", choices=TIERS, default="fast")
        sub.add_argument("--case", action="append", default=[], metavar="ID")
        sub.add_argument("--out", type=Path, metavar="DIR")
        if command != "run":
            sub.add_argument("--perf-reference", type=Path, metavar="FILE")
        if command == "diff":
            sub.add_argument("--update", action="store_true")
    args = parser.parse_args(argv)
    out = (args.out or ROOT / ".cache/cam-acceptance" / args.tier).resolve()
    try:
        if out.is_relative_to(METRICS.resolve()):
            raise ValueError("Run output must be outside the tracked metrics directory")
        registry = read_json(METRICS / "strategies.json")
        if len(set(args.case)) != len(args.case):
            raise ValueError("Each --case ID may be supplied once")
        for case_id in args.case:
            baseline_path(registry, case_id, args.tier)
        with output_lock(out):
            if args.command == "run":
                return run(args.tier, args.case, out, registry)
            return diff(args.tier, args.case, out, registry,
                        args.command == "update" or args.update, args.perf_reference)
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        print(f"acceptance: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
