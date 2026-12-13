"""Tests for scripts/bench_run.py.

RealComparatorTests run scripts/bench_run.py with its real sibling bench_compare.py.
StandinTests copy bench_run.py to a temp dir next to a tiny stand-in comparator,
only to provoke comparator failures the real one cannot (unexpected exit code,
missing or mismatched JSON, missing comparator) and runner failures that stop
before any comparison. This file is also the test producer
(test_bench_run.py produce SCHEMA MODE ROUND [SCALE]).
"""
import csv
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUNNER = ROOT / "scripts" / "bench_run.py"
STANDIN = r'''import json, os, sys
a = sys.argv[1:]
rc, jexit = int(os.environ.get("STANDIN_RC", "0")), os.environ.get("STANDIN_JEXIT")
if os.environ.get("STANDIN_NOJSON") is None:
    json.dump({"exit": rc if jexit is None else int(jexit), "argv": a}, open(a[a.index("--json") + 1], "w"))
sys.stderr.write("x" * 100000)
sys.exit(rc)
'''
FLAT = ["--key", "bench", "--metric", "ns", "--expected-rows", "3"]
# engine schema: preexisting round column "pair", two engines per (suite, case) key,
# and the excluded engine leaves p99_ms empty. Selection is the comparator's job.
ENGINE = ["--key", "suite,case", "--metric", "lat=p50_ms+p99_ms", "--expected-rows", "8",
          "--round", "pair", "--where", "engine=session"]


def produce(schema, mode, rnd, scale=1.0):
    if schema == "flat":
        rows = ["bench,ns,allocs"] + [f"b{i},{100 * (i + 1) * scale:.1f},{i}" for i in range(3)]
    else:
        rows = ["suite,case,engine,pair,p50_ms,p99_ms"]
        for i in range(4):
            rows.append(f"s{i // 2},c{i % 2},session,{rnd},{2.0 * scale:.2f},{5.0 * scale:.2f}")
            rows.append(f"s{i // 2},c{i % 2},pool,{rnd},{9.0:.2f},")
    print(f"producer {schema} {mode} {rnd}", file=sys.stderr)
    if mode == "fail":
        print("boom: simulated crash", file=sys.stderr)
        sys.exit(3)
    if mode == "sleep":
        time.sleep(30)
    if mode == "empty":
        return
    if mode == "short":
        rows = rows[:-1]
    if mode == "dupkey":  # a selected key twice: only the comparator judges this
        rows[-1] = rows[-2]
    if mode == "wronground":
        rows = [r.replace(f",{rnd},", ",1,") for r in rows]
    if mode == "badquote":  # unterminated quote, still the right field and row counts
        rows[-1] = rows[-1].rsplit(",", 1)[0] + ',"2'
    text = "\n".join(rows) + "\n"
    if mode == "trunc":
        text = text[:-4]
    sys.stdout.write(text)


def prod(schema, mode="ok", scale="1"):
    return json.dumps([sys.executable, str(Path(__file__).resolve()), "produce", schema, mode,
                       "{round}", scale])


class Base(unittest.TestCase):
    runner = RUNNER

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)

    def run_bench(self, base, cand, schema, rounds=2, extra=(), env=None, out="ev"):
        out = self.tmp / out
        cmd = [sys.executable, str(self.runner), "--base-cmd", base, "--cand-cmd", cand,
               "--rounds", str(rounds), "--out", str(out), "--timeout", "5", *schema, *extra]
        p = subprocess.run(cmd, capture_output=True, text=True, env={**os.environ, **(env or {})})
        man = json.loads((out / "manifest.json").read_text()) if (out / "manifest.json").exists() else None
        return p, out, man


class RealComparatorTests(Base):
    def check_json(self, p, out):
        doc = json.loads((out / "compare.json").read_text())
        self.assertEqual(doc["exit"], p.returncode)
        for k in ("columns", "cases", "problems", "metric"):
            self.assertIn(k, doc)
        return doc

    def test_flat_schema_injects_round_alternates_and_passes(self):
        p, out, man = self.run_bench(prod("flat"), prod("flat"), FLAT, rounds=3)
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertEqual([(r["round"], r["side"]) for r in man["runs"]],
                         [("r1", "base"), ("r1", "cand"), ("r2", "cand"), ("r2", "base"),
                          ("r3", "base"), ("r3", "cand")])
        with (out / "base.csv").open() as f:
            rows = list(csv.DictReader(f))
        self.assertEqual(len(rows), 9)
        self.assertEqual({r["round"] for r in rows}, {"r1", "r2", "r3"})
        self.assertIn("bench_wall_s", rows[0])
        for r in man["runs"]:
            self.assertTrue(Path(r["stdout"]).is_file() and Path(r["stderr"]).is_file())
        self.check_json(p, out)
        self.assertIn("verdict: OK", (out / "summary.txt").read_text())

    def test_slow_candidate_regresses(self):
        p, out, man = self.run_bench(prod("flat"), prod("flat", scale="3"), FLAT, rounds=3)
        self.assertEqual(p.returncode, 1, p.stdout + p.stderr)
        self.assertEqual(man["verdict"], "REGRESSION")
        self.assertIn("slower 3", man["comparison"])
        self.check_json(p, out)

    def test_engine_schema_preexisting_round_selected_subset(self):
        p, out, _ = self.run_bench(prod("engine"), prod("engine"), ENGINE, rounds=3)
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        with (out / "cand.csv").open() as f:
            header = next(csv.reader(f))
        self.assertEqual(header, ["suite", "case", "engine", "pair", "p50_ms", "p99_ms", "bench_wall_s"])
        self.check_json(p, out)

    def test_engine_schema_regression_in_selected_subset(self):
        p, out, _ = self.run_bench(prod("engine"), prod("engine", scale="3"), ENGINE, rounds=3)
        self.assertEqual(p.returncode, 1, p.stdout + p.stderr)
        self.check_json(p, out)

    def test_duplicate_selected_key_is_judged_by_comparator(self):
        p, out, man = self.run_bench(prod("engine"), prod("engine", "dupkey"), ENGINE)
        self.assertEqual(p.returncode, 2, p.stdout + p.stderr)
        self.assertEqual(len(man["runs"]), 4)  # runner accepted every run
        self.assertIn("compare_returncode", man)


class StandinTests(Base):
    def setUp(self):
        super().setUp()
        sdir = self.tmp / "scripts"
        sdir.mkdir()
        shutil.copy(RUNNER, sdir / "bench_run.py")
        (sdir / "bench_compare.py").write_text(STANDIN)
        self.runner = sdir / "bench_run.py"

    def test_failure_modes_fail_closed(self):
        cases = {"fail": "nonzero exit 3", "empty": "empty stdout", "short": "expected exactly 3",
                 "trunc": "truncated", "badquote": "malformed CSV", "sleep": "timeout"}
        for mode, msg in cases.items():
            with self.subTest(mode=mode):
                p, out, man = self.run_bench(prod("flat"), prod("flat", mode), FLAT,
                                             extra=["--timeout", "1"], out="ev-" + mode)
                self.assertEqual(p.returncode, 2)
                self.assertIn(msg, p.stderr)
                self.assertEqual(man["verdict"], "INVALID")
                self.assertFalse((out / "compare.json").exists())
        self.assertNotIn("boom", (self.tmp / "ev-fail" / "summary.txt").read_text())
        self.assertIn("boom", next((self.tmp / "ev-fail" / "raw").glob("*cand.stderr.log")).read_text())

    def test_preexisting_round_mismatch_fails_closed(self):
        p, out, _ = self.run_bench(prod("engine"), prod("engine", "wronground"), ENGINE)
        self.assertEqual(p.returncode, 2)
        self.assertIn("preexisting round column pair", p.stderr)
        self.assertFalse((out / "compare.json").exists())

    def test_missing_producer_and_missing_column(self):
        p, _, _ = self.run_bench(json.dumps([str(self.tmp / "nope")]), prod("flat"), FLAT)
        self.assertEqual(p.returncode, 2)
        self.assertIn("cannot start producer", p.stderr)
        p, _, _ = self.run_bench(prod("flat"), prod("flat"),
                                 ["--key", "bench", "--metric", "zz", "--expected-rows", "3"], out="e2")
        self.assertIn("missing columns", p.stderr)
        self.assertEqual(p.returncode, 2)

    def test_argument_validation(self):
        bad = [["--metric", "allocs"], ["--timeout", "nan"], ["--timeout", "inf"], ["--timeout", "0"],
               ["--compare-timeout", "-1"], ["--round-prefix", "../x"], ["--round-prefix", ""],
               ["--round", "bench_wall_s"], ["--round", "bench"], ["--tolerance", "1", "--tolerance", "2"]]
        for i, extra in enumerate(bad):
            with self.subTest(extra=extra):
                p, out, _ = self.run_bench(prod("flat"), prod("flat"), FLAT, extra=extra, out=f"a{i}")
                self.assertEqual(p.returncode, 2)
                self.assertFalse(out.exists())
        p, _, _ = self.run_bench("echo hi", prod("flat"), FLAT, out="a-json")
        self.assertIn("not JSON", p.stderr)

    def test_no_clobber(self):
        (self.tmp / "ev").mkdir()
        p, _, man = self.run_bench(prod("flat"), prod("flat"), FLAT)
        self.assertEqual(p.returncode, 2)
        self.assertIn("refusing to clobber", p.stderr)
        self.assertIsNone(man)

    def test_comparator_contract_violations(self):
        cases = {"7": ({"STANDIN_RC": "7"}, "unexpected code"),
                 "nojson": ({"STANDIN_NOJSON": "1"}, "without writing JSON"),
                 "mismatch": ({"STANDIN_RC": "1", "STANDIN_JEXIT": "0"}, "does not match")}
        for name, (env, msg) in cases.items():
            with self.subTest(name=name):
                p, _, man = self.run_bench(prod("flat"), prod("flat"), FLAT, env=env, out="c" + name)
                self.assertEqual(p.returncode, 2)
                self.assertIn(msg, p.stderr)
                self.assertLess(len(p.stderr), 2000)  # comparator stderr is never echoed
        (self.runner.parent / "bench_compare.py").unlink()
        p, _, _ = self.run_bench(prod("flat"), prod("flat"), FLAT, out="cgone")
        self.assertEqual(p.returncode, 2)
        self.assertIn("comparator not found", p.stderr)


if __name__ == "__main__":
    if sys.argv[1:2] == ["produce"]:
        produce(*sys.argv[2:5], float(sys.argv[5]) if len(sys.argv) > 5 else 1.0)
    else:
        unittest.main()
