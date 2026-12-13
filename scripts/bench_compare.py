#!/usr/bin/env python3
"""Compare matched, qualified benchmark observations from existing CSV results.

usage:
  scripts/bench_compare.py BASE.csv [CAND.csv] --key COLS --metric [NAME=]COL[+COL...]
      [--base PRED]... [--cand PRED]... [--where PRED]... [--require PRED]...
      [--same COLS] [--no-increase COLS] [--round COL [--repeats N]]
      [--tolerance 0.05] [--floor 0] [--top 3] [--json PATH|-]

A predicate is COL=V (V may be a|b alternatives), COL!=V, COL<V, COL<=V, COL>V
or COL>=V. --base/--cand/--where select each side's rows; --require must hold
on both sides of every pair. The metric is lower-is-better. See
docs/benchmarks.md. Exit 0 clean, 1 regression or disqualified case, 2 broken
comparison (bad input, unmatched, ambiguous, missing repeats, invalid or
nonfinite values).
"""
import argparse
import csv
import json
import math
import operator
import re
import statistics
import sys
from decimal import Decimal

PREDICATE = re.compile(r"^\s*([^<>=!\s]+)\s*(!=|<=|>=|==|=|<|>)\s*(.*?)\s*$")
ORDER = {"<": operator.lt, "<=": operator.le, ">": operator.gt, ">=": operator.ge}
NUMBER = re.compile(r"[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?")
NONFINITE = re.compile(r"[+-]?(s?nan\d*|inf|infinity)", re.IGNORECASE)
# Case-level outcomes, most serious first. The first four break the comparison.
KINDS = ("invalid", "ambiguous", "unmatched", "repeats", "failed", "differs", "worse")


class Broken(Exception):
    pass


def decimal(text):
    """The exact value of a plain decimal literal, else None."""
    text = text.strip()
    if not NUMBER.fullmatch(text):
        return None
    try:
        value = Decimal(text)
    except ArithmeticError:  # an exponent beyond the decimal module's range
        return None
    return value if value.is_finite() else None


def finite(text):
    """A metric value as a finite float, else None."""
    value = decimal(text)
    if value is None:
        return None
    value = float(value)
    return value if math.isfinite(value) else None


def missing(text):
    """A blank or nonfinite value identifies nothing."""
    return not text.strip() or bool(NONFINITE.fullmatch(text.strip()))


def plain(text):
    text = text.strip()
    return text.lower() if text.lower() in ("true", "false") else text


def same_value(a, b):
    x, y = decimal(a), decimal(b)
    if x is not None and y is not None:
        return x == y
    return plain(a) == plain(b)


def key_part(text):
    """Exact numbers match by value (0.5 = 0.50), other text by itself."""
    if missing(text):
        return None
    value = decimal(text)
    return (0, value) if value is not None else (1, plain(text))


def predicate(text):
    match = PREDICATE.match(text)
    if not match:
        raise Broken(f"bad predicate {text!r}: use COL=V, COL!=V, COL<V, COL<=V, COL>V or COL>=V")
    column, op, value = match.groups()
    op = "=" if op == "==" else op
    if op in ORDER and decimal(value) is None:
        raise Broken(f"predicate {text!r} compares with a non-number")
    return column, op, value, text.strip()


def failure(pred, row):
    """None when the predicate holds, else why not."""
    column, op, value, text = pred
    actual = row[column]
    if op in ORDER:
        x = decimal(actual)
        holds = x is not None and ORDER[op](x, decimal(value))
    else:
        hit = any(same_value(actual, option) for option in value.split("|"))
        holds = hit if op == "=" else not hit
    return None if holds else f"{text} ({column}={actual!r})"


def columns(text):
    return [c.strip() for c in text.split(",") if c.strip()] if text else []


def load(path):
    try:
        with open(path, newline="") as handle:
            reader = csv.DictReader(handle)
            header = reader.fieldnames or []
            rows, bad = [], []
            for row in reader:
                where = f"{path}:{reader.line_num}"
                if None in row or None in row.values():
                    bad.append(f"{where}: {len(header)} columns expected")
                else:
                    rows.append((where, row))
    except OSError as error:
        raise Broken(f"{path}: {error.strerror}")
    if not header:
        raise Broken(f"{path}: no header")
    return header, rows, bad


def total(parts):
    """The finite sum of finite parts, else None."""
    try:
        value = math.fsum(parts)
    except OverflowError:
        return None
    return value if math.isfinite(value) else None


def summarize(pairs, tolerance, floor):
    """Medians and the judgement, or None when any figure overflows."""
    base = [p["base"] for p in pairs]
    cand = [p["cand"] for p in pairs]
    b, c = statistics.median(base), statistics.median(cand)
    d = statistics.median([y - x for x, y in zip(base, cand)])
    rel = d / b if b > 0 else None
    margin = max(tolerance * abs(b), floor)
    if not all(math.isfinite(v) for v in (b, c, d, margin, 0.0 if rel is None else rel)):
        return None
    status = "slower" if d > margin else "faster" if d < -margin else "same"
    return {"status": status, "n": len(pairs), "base": b, "cand": c, "delta": d, "rel": rel}


def compare(args):
    metric_name, _, expr = args.metric.rpartition("=")
    metric_cols = [c.strip() for c in expr.split("+") if c.strip()]
    if not metric_cols:
        raise Broken(f"bad metric {args.metric!r}")
    metric_name = metric_name or expr
    keys = columns(args.key)
    if not keys:
        raise Broken("--key needs at least one column")
    if not (math.isfinite(args.tolerance) and args.tolerance >= 0 and math.isfinite(args.floor) and args.floor >= 0):
        raise Broken("--tolerance and --floor must be finite and non-negative")
    if args.repeats is not None and (args.repeats < 1 or not args.round):
        raise Broken("--repeats needs --round and a positive count")
    where = [predicate(p) for p in args.where]
    picks = {"base": where + [predicate(p) for p in args.base],
             "cand": where + [predicate(p) for p in args.cand]}
    require = [predicate(p) for p in args.require]
    same, no_increase = columns(args.same), columns(args.no_increase)
    pair_keys = keys + ([args.round] if args.round else [])

    files = {"base": args.base_csv, "cand": args.cand_csv or args.base_csv}
    if not args.cand_csv and not (args.base or args.cand):
        raise Broken("one CSV needs --base and/or --cand selectors to tell the sides apart")
    problems = {k: [] for k in KINDS}
    # A case is held, and never timed, by any problem among its rows.
    cases, rounds = {}, {}

    def case_of(k, row):
        return cases.setdefault(k[:len(keys)], {"case": "/".join(row[c] for c in keys),
                                                "pairs": [], "reasons": {}, "held": []})

    loaded, indexed, picked = {}, {}, {}
    for side, path in files.items():
        if path not in loaded:
            loaded[path] = load(path)
            problems["invalid"] += loaded[path][2]
        header, rows, _ = loaded[path]
        used = pair_keys + metric_cols + same + no_increase + [p[0] for p in picks[side] + require]
        absent = sorted(set(used) - set(header))
        if absent:
            raise Broken(f"{path}: missing columns {', '.join(absent)}")
        chosen = [(w, r) for w, r in rows if all(failure(p, r) is None for p in picks[side])]
        if not chosen:
            raise Broken(f"{side} selects no rows from {path}")
        picked[side] = {w for w, _ in chosen}
        index, seen = {}, {}
        for w, r in chosen:
            k = tuple(key_part(r[c]) for c in pair_keys)
            if None in k:
                bad = [f"{c}={r[c]!r}" for c, v in zip(pair_keys, k) if v is None]
                problems["invalid"].append(f"{w}: {', '.join(bad)}")
                if None not in k[:len(keys)]:
                    case_of(k, r)["held"].append("invalid")
                continue
            case_of(k, r)
            rounds.setdefault(k[:len(keys)], {"base": set(), "cand": set()})[side].add(k)
            if k in seen:
                problems["ambiguous"].append(f"{side} {'/'.join(r[c] for c in pair_keys)}: {seen[k]} and {w}"
                                             + ("" if args.round else " (repeats need --round)"))
                cases[k[:len(keys)]]["held"].append("ambiguous")
                index[k] = None
            else:
                seen[k], index[k] = w, (w, r)
        indexed[side] = index
    overlap = picked["base"] & picked["cand"]
    if overlap:
        raise Broken(f"rows selected by both sides, e.g. {sorted(overlap)[0]}")

    base_index, cand_index = indexed["base"], indexed["cand"]
    for k in sorted(set(base_index) | set(cand_index)):
        entry = cases[k[:len(keys)]]
        if k not in base_index or k not in cand_index:
            only = base_index.get(k) or cand_index.get(k)
            if only:  # an ambiguous key is already reported
                label = "/".join(only[1][col] for col in pair_keys)
                problems["unmatched"].append(f"{label}: no {'cand' if k in base_index else 'base'} row")
            entry["held"].append("unmatched")
            continue
        if base_index[k] is None or cand_index[k] is None:
            continue
        (bw, br), (cw, cr) = base_index[k], cand_index[k]
        pair = {"round": br[args.round] if args.round else None, "base_row": bw, "cand_row": cw}
        entry["pairs"].append(pair)
        why = [f"{s}: {f}" for s, row in (("base", br), ("cand", cr))
               for f in (failure(p, row) for p in require) if f]
        if why:
            entry["reasons"].setdefault("failed", []).extend(why)
            continue
        values = {}
        for s, row, w in (("base", br, bw), ("cand", cr, cw)):
            parts = [finite(row[col]) for col in metric_cols]
            value = None if None in parts else total(parts)
            if value is None:
                bad = [f"{col}={row[col]!r}" for col, v in zip(metric_cols, parts) if v is None]
                entry["reasons"].setdefault("invalid", []).append(f"{w}: {', '.join(bad) or 'sum overflows'}")
            else:
                values[s] = value
        pair.update(values)
        for col in same:  # evidence: literal text, so digests keep leading zeros
            if missing(br[col]) or missing(cr[col]):
                entry["reasons"].setdefault("invalid", []).append(f"{bw}/{cw}: {col} {br[col]!r} vs {cr[col]!r}")
            elif br[col] != cr[col]:
                entry["reasons"].setdefault("differs", []).append(f"{col} {br[col]!r} vs {cr[col]!r}")
        for col in no_increase:
            x, y = decimal(br[col]), decimal(cr[col])
            if x is None or y is None:
                entry["reasons"].setdefault("invalid", []).append(f"{bw}/{cw}: {col} {br[col]!r} vs {cr[col]!r}")
            elif y > x:
                entry["reasons"].setdefault("worse", []).append(f"{col} {br[col]} -> {cr[col]}")

    if args.repeats is not None:
        for ck, entry in cases.items():
            got = {s: len(v) for s, v in rounds.get(ck, {"base": (), "cand": ()}).items()}
            if got["base"] != args.repeats or got["cand"] != args.repeats:
                problems["repeats"].append(f"{entry['case']}: base {got['base']}, cand {got['cand']} rounds,"
                                           f" {args.repeats} expected")
                entry["held"].append("repeats")

    for ck in sorted(cases):
        entry = cases[ck]
        entry["held"] = sorted(set(entry["held"]), key=KINDS.index)
        for kind in KINDS:
            reasons = entry["reasons"].get(kind)
            if reasons or kind in entry["held"]:
                entry["status"] = kind
                if reasons:  # held kinds are already reported row by row
                    more = f" (+{len(reasons) - 1} more)" if len(reasons) > 1 else ""
                    problems[kind].append(f"{entry['case']}: {reasons[0]}{more}")
                break
        else:
            summary = summarize(entry["pairs"], args.tolerance, args.floor)
            if summary is None:
                entry["status"] = "invalid"
                problems["invalid"].append(f"{entry['case']}: medians or delta overflow")
            else:
                entry.update(summary)
    # Both sides select rows, so no case at all leaves unmatched or ambiguous keys.
    # A case missing from every input cannot be seen here.
    return metric_name, metric_cols, [cases[ck] for ck in sorted(cases)], problems


def side_label(path, preds):
    return path + (f"[{' & '.join(preds)}]" if preds else "")


def render(args, metric_name, metric_cols, cases, problems):
    clean = [c for c in cases if c["status"] in ("faster", "same", "slower")]
    count = {s: sum(c["status"] == s for c in clean) for s in ("faster", "same", "slower")}
    broken = any(problems[k] for k in KINDS[:4])
    bad = count["slower"] or problems["failed"] or problems["differs"] or problems["worse"]
    code = 2 if broken else 1 if bad else 0
    ns = sorted({c["n"] for c in clean})
    lines = [f"{metric_name} ({'+'.join(metric_cols)}, lower is better): "
             f"{side_label(args.base_csv, args.where + args.base)} -> "
             f"{side_label(args.cand_csv or args.base_csv, args.where + args.cand)}",
             f"cases {len(cases)} (pairs/case {','.join(map(str, ns)) or '-'}): "
             f"faster {count['faster']}, same {count['same']}, slower {count['slower']}; "
             + ", ".join(f"{k} {len(v)}" for k, v in problems.items())]

    def order(c):
        return c["rel"] if c["rel"] is not None else math.copysign(math.inf, c["delta"]) if c["delta"] else 0.0

    def row(c):
        rel = f"{c['rel']:+.1%}" if c["rel"] is not None else "base 0"
        return (f"  {c['status']:<6} {c['case']}: {c['base']:.4g} -> {c['cand']:.4g} "
                f"delta {c['delta']:+.4g} ({rel}) n={c['n']}")
    ranked = sorted(clean, key=order, reverse=True)
    shown = ranked if len(ranked) <= 2 * args.top else ranked[:args.top] + ranked[-args.top:]
    if len(shown) < len(ranked):
        lines.append(f" worst {args.top} and best {args.top} of {len(ranked)}:")
    lines += [row(c) for c in shown]
    for kind, items in problems.items():
        lines += [f"  {kind.upper()} {item}" for item in items[:args.top]]
        if len(items) > args.top:
            lines.append(f"  {kind.upper()} +{len(items) - args.top} more (--json)")
    reasons = [f"{len(v)} {k}" for k, v in problems.items() if v]
    if count["slower"]:
        reasons.insert(0, f"{count['slower']} slower")
    verdict = {2: "BROKEN", 1: "REGRESSION", 0: "OK"}[code]
    claim = "" if code or not count["faster"] else f": {count['faster']} faster, none slower"
    lines.append(f"verdict {verdict}{claim}" + (f": {', '.join(reasons)}; no speedup claimed" if code else ""))
    return code, "\n".join(lines)


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter,
                                     usage=argparse.SUPPRESS)
    parser.add_argument("base_csv")
    parser.add_argument("cand_csv", nargs="?")
    parser.add_argument("--key", required=True, help="identity columns of a case, comma separated")
    parser.add_argument("--metric", required=True, help="[NAME=]COL[+COL...], summed per observation")
    parser.add_argument("--round", help="repeat column: pairs match on key+round, medians per case")
    parser.add_argument("--repeats", type=int, metavar="N", help="rounds every case must have on each side")
    parser.add_argument("--base", action="append", default=[], metavar="PRED", help="select base rows")
    parser.add_argument("--cand", action="append", default=[], metavar="PRED", help="select candidate rows")
    parser.add_argument("--where", action="append", default=[], metavar="PRED", help="select rows on both sides")
    parser.add_argument("--require", action="append", default=[], metavar="PRED",
                        help="qualification that must hold on both sides")
    parser.add_argument("--same", help="columns that must be equal within each pair")
    parser.add_argument("--no-increase", help="lower-is-better quality columns the candidate must not raise")
    parser.add_argument("--tolerance", type=float, default=0.05, help="relative change counted as noise")
    parser.add_argument("--floor", type=float, default=0.0, help="absolute change counted as noise")
    parser.add_argument("--top", type=int, default=3, help="worst/best rows and problems shown")
    parser.add_argument("--json", metavar="PATH", help="write full evidence as JSON ('-' for stdout)")
    args = parser.parse_args(argv)
    try:
        metric_name, metric_cols, cases, problems = compare(args)
    except Broken as error:
        print(f"bench_compare: BROKEN: {error}", file=sys.stderr)
        return 2
    code, text = render(args, metric_name, metric_cols, cases, problems)
    if args.json:
        evidence = json.dumps({"metric": metric_name, "columns": metric_cols, "exit": code,
                               "problems": problems, "cases": cases}, indent=1, allow_nan=False)
        if args.json == "-":
            print(evidence)
            return code
        with open(args.json, "w") as handle:
            handle.write(evidence + "\n")
    print(text)
    return code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
