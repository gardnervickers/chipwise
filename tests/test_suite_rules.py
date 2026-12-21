"""The slow list only shrinks, slow gate tests are named, and the suite has a cap."""

import json

import pytest

from scripts import suite_rules
from scripts.suite_rules import per_test_verdict, slow_allowances, slow_list_problems, suite_time_verdict


def test_a_test_added_to_the_slow_list_is_refused_unless_allowed():
    before = [("chipwise-cam", "old")]
    now = [("chipwise-cam", "old"), ("chipwise-cam", "new")]
    problems = slow_list_problems(now, before, [])
    assert len(problems) == 1 and "chipwise-cam new was added" in problems[0]
    assert slow_list_problems(now, before, [("chipwise-cam", "new")]) == []
    # Removing tests, or moving none, is always fine.
    assert slow_list_problems([], before, []) == []
    assert slow_list_problems(before, before, []) == []


def test_an_allowance_for_a_test_that_is_not_on_the_list_is_refused():
    problems = slow_list_problems([("chipwise-cam", "old")], [("chipwise-cam", "old")], [("chipwise-cam", "gone")])
    assert len(problems) == 1 and "allows chipwise-cam gone" in problems[0]


def test_an_allowance_names_its_reason_and_who_approved_it(tmp_path):
    path = tmp_path / "slow-tests.allow.json"
    entry = {"package": "chipwise-cam", "test": "new", "reason": "plans the mold once", "approved_by": "Gardner"}
    path.write_text(json.dumps([entry]))
    assert slow_allowances(path) == [("chipwise-cam", "new")]
    for missing in ("reason", "approved_by"):
        path.write_text(json.dumps([{**entry, missing: " "}]))
        with pytest.raises(ValueError, match=missing):
            slow_allowances(path)
    assert slow_allowances(tmp_path / "absent.json") == []


def test_the_committed_allowances_only_name_tests_on_the_slow_list():
    now = suite_rules.parse_slow_list(suite_rules.SLOW_LIST.read_text())
    assert slow_list_problems(now, now, slow_allowances()) == []


def test_gate_tests_over_the_budget_are_named_and_over_the_limit_fail():
    over = [(75.0, "chipwise-cam", "whole_part"), (12.0, "chipwise-cam", "coupon"), (6.0, "chipwise-post", "near")]
    lines, passed = per_test_verdict(over, load=10, max_load=32, enforced=True, budget=5, limit=60)
    assert not passed
    assert lines[0].startswith("3 gate test(s) took over the 5 s budget, 93 s in all")
    assert any("chipwise-post near" in line for line in lines)
    assert "1 of them took over the 60 s limit:" in lines
    # Under the limit they are named and the gate passes.
    lines, passed = per_test_verdict(over[1:], load=10, max_load=32, enforced=True, budget=5, limit=60)
    assert passed and len(lines) == 3
    assert per_test_verdict([], load=10, max_load=32, enforced=True) == ([], True)
    # Until the limit is switched on, a test over it is named and the gate passes.
    lines, passed = per_test_verdict(over, load=10, max_load=32, enforced=False, budget=5, limit=60)
    assert passed and "1 of them took over the 60 s limit:" in lines and lines[-1].startswith("Reported only")


def test_timed_failures_are_reported_but_not_enforced_on_an_overloaded_host():
    over = [(75.0, "chipwise-cam", "whole_part")]
    lines, passed = per_test_verdict(over, load=50, max_load=32, enforced=True, budget=5, limit=60)
    assert passed and lines[-1].startswith("Not enforced: the host's load is 50.0")
    line, passed = suite_time_verdict(412, 64, load=50, max_load=32, enforced=True)
    assert passed and "OVER by 112 s" in line and "Not enforced" in line


def test_suite_time_is_reported_against_the_cap_and_fails_over_it_once_enforced():
    line, passed = suite_time_verdict(254, 64, load=14, max_load=32, enforced=True)
    assert passed and line.startswith("SUITE TIME 254 s of the 300 s cap: under by 46 s.")
    assert "Slow tier still outside the suite: 64 test(s)" in line
    line, passed = suite_time_verdict(412, 0, load=14, max_load=32, enforced=False)
    assert passed and "OVER by 112 s" in line and "Reported only" in line
    line, passed = suite_time_verdict(412, 0, load=14, max_load=32, enforced=True)
    assert not passed and "The check fails" in line


def test_the_cap_is_five_minutes_and_the_budget_a_few_seconds():
    assert suite_rules.SUITE_CAP == 300
    assert suite_rules.TEST_BUDGET <= 5


def test_the_cap_counts_running_the_tests_and_reports_the_build_beside_it():
    line, passed = suite_time_verdict(194, 2, load=14, max_load=32, enforced=True, build=247)
    assert passed
    assert line.startswith("SUITE TIME 194 s of the 300 s cap: under by 106 s.")
    assert "Rust build 247 s, outside the cap." in line


def test_the_full_check_builds_the_rust_tests_before_its_lanes(tmp_path, monkeypatch):
    from scripts import check

    built = []
    monkeypatch.setattr(check.subprocess, "run", lambda command, **kwargs: built.append(
        (command, kwargs["stdout"].name, kwargs["check"])))
    plan = check.full_plan(tmp_path)
    names = [step.name for step in plan]
    build = plan[names.index(check.BUILD_RUST_STEP)]
    rust = plan[names.index("Rust tests")]
    assert not build.lane and rust.lane == "rust"
    assert plan.index(build) < plan.index(rust)
    build.action()
    cargo, nextest = built
    assert cargo[0] == ("cargo", "metadata", "--locked", "--format-version", "1")
    assert nextest[0] == ("cargo", "nextest", "list", "--locked", "--cargo-profile", "ci",
                          "--workspace", "--list-type", "binaries-only", "--message-format", "json")
    assert cargo[1:] == (str(tmp_path / "cargo.json"), True)
    assert nextest[1:] == (str(tmp_path / "binaries.json"), True)
    assert rust.action[-3:] == ("--build-metadata", str(tmp_path), "--workspace")
