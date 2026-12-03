"""Exercise Rust test tier selection without calling Cargo."""

import re

from scripts.rust_tests import ROOT, commands, slow_filter, slow_tests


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
