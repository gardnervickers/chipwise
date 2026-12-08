"""Exercise Rust test tier selection without calling Cargo."""

import re

from scripts.rust_tests import ROOT, commands, release_oracles, slow_filter, slow_tests


def test_slow_list_names_one_existing_test_function_each():
    tests = slow_tests()
    assert tests and len(set(tests)) == len(tests)
    for package, name in tests:
        sources = (ROOT / "crates" / package).rglob("*.rs")
        hits = [path for path in sources
                if re.search(rf"\bfn {re.escape(name)}\s*\(", path.read_text(errors="replace"))]
        assert len(hits) == 1, (package, name, hits)


def test_gate_excludes_and_slow_selects_the_same_filterset(monkeypatch):
    monkeypatch.delenv("CHIPWISE_TEST_JOBS", raising=False)
    monkeypatch.setenv("RUST_TEST_THREADS", "8")
    tests = [("chipwise-cam", "a"), ("chipwise-gate", "b")]
    expression = slow_filter(tests)
    assert expression == "(package(chipwise-cam) & test(/(^|::)a$/)) | (package(chipwise-gate) & test(/(^|::)b$/))"
    gate = commands(["--workspace"], "gate", True, tests)
    slow = commands(["--workspace"], "slow", True, tests)
    assert gate[0][-2:] == ("-E", f"not ({expression})")
    assert slow[0][-3:] == ("-E", expression, "--no-tests=pass")
    assert slow[0][slow[0].index("--profile") + 1] == "slow"
    assert slow[0][slow[0].index("--test-threads") + 1] == "4"
    assert gate[1] == ("cargo", "test", "--locked", "--profile", "ci", "--doc", "--workspace")
    assert len(slow) == 1


def test_gate_without_nextest_skips_slow_tests_by_name():
    assert commands(["-p", "chipwise-cam"], "gate", False, [("chipwise-cam", "a")]) == [
        ("cargo", "test", "--locked", "--profile", "ci", "-p", "chipwise-cam", "--", "--skip", "a")]


def test_release_oracles_are_ignored_tests_that_exist_once_and_are_not_slow_tests():
    oracles = release_oracles()
    assert oracles and len(set(oracles)) == len(oracles)
    assert not set(oracles) & set(slow_tests())
    for package, name in oracles:
        marked = [path for path in (ROOT / "crates" / package).rglob("*.rs")
                  if re.search(rf'#\[ignore = "release oracle[^"]*"\]\s*fn {re.escape(name)}\s*\(',
                               path.read_text(errors="replace"))]
        assert len(marked) == 1, (package, name, marked)


def test_the_slow_tier_also_runs_the_release_oracles_and_the_gate_does_not():
    tests = [("chipwise-cam", "a")]
    oracles = [("chipwise-contact", "full_count")]
    slow = commands(["--workspace"], "slow", True, tests, oracles)
    assert len(slow) == 2
    assert slow[1][-5:] == ("--run-ignored", "ignored-only", "-E", slow_filter(oracles), "--no-tests=pass")
    assert slow[1][slow[1].index("--profile") + 1] == "slow"
    everything = commands(["--workspace"], "all", True, tests, oracles)
    assert everything[1][-5:] == slow[1][-5:]
    gate = commands(["--workspace"], "gate", True, tests, oracles)
    assert all("--run-ignored" not in command for command in gate)
