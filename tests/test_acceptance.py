"""Exercise acceptance diffs with tiny reports independent of the Rust build."""

from copy import deepcopy
from pathlib import Path

import pytest

from scripts import acceptance

CASE = "coupon/demo/tool"
TIER = "fast"


@pytest.fixture
def reports(tmp_path, monkeypatch):
    metrics = tmp_path / "metrics"
    out = tmp_path / "run"
    bands = acceptance.read_json(acceptance.METRICS / "bands.json")
    monkeypatch.setattr(acceptance, "METRICS", metrics)
    acceptance.write_json(metrics / "strategies.json", {CASE: "reference"})
    acceptance.write_json(metrics / "bands.json", bands)
    baseline = {
        "case_id": CASE,
        "tier": TIER,
        "spacing_mm": 0.18,
        "passed": True,
        "metrics": {"leftover_max_mm": 0.1, "point_count": 7, "faces": {"floor": {}},
                    "per_operation": {"face": {}, "pocket": {}}},
        "gates": [{"name": "leftover", "pass": True, "value": 0.1, "metric": "leftover_max_mm"}],
        "mutations": [{"name": "skip-cut", "passed": True}],
    }
    path = metrics / "reference" / acceptance.case_path(CASE, TIER)
    acceptance.write_json(path, baseline)

    def write_run(*reports):
        cases = {}
        for report in reports:
            case_id = report["case_id"]
            acceptance.write_json(out / acceptance.case_path(case_id, TIER), report)
            cases[case_id] = {"report": True, "error": None}
        acceptance.write_json(out / "run.json", {
            "tier": TIER, "passed": True, "selected": [], "cases": cases,
        })

    return out, path, deepcopy(baseline), write_run


def test_flags_beyond_band_and_outcome_and_structure_changes(reports, capsys):
    out, _, actual, write_run = reports
    actual["metrics"]["leftover_max_mm"] = 0.2
    actual["metrics"]["point_count"] = 14
    actual["metrics"]["faces"] = {"shelf": {}}
    del actual["metrics"]["per_operation"]["pocket"]
    actual["gates"][0]["pass"] = False
    actual["gates"].append({"name": "added", "pass": True})
    actual["mutations"][0]["passed"] = False
    write_run(actual)

    assert acceptance.main(["diff", "--out", str(out)]) == 1
    stdout = capsys.readouterr().out
    assert "/metrics/leftover_max_mm | metric | 0.1 | 0.2 | 0.1 | 1.8e-05 | FAIL" in stdout
    assert "/metrics/point_count | metric | 7 | 14 | 7 | 7 | FAIL" in stdout
    assert "/gates/leftover/pass | gate verdict flipped | true | false" in stdout
    assert "/mutations/skip-cut/passed | mutation outcome changed" in stdout
    assert "/metrics/faces/floor | face set removed" in stdout
    assert "/metrics/faces/shelf | face set added" in stdout
    assert "/metrics/per_operation/pocket | operation removed" in stdout
    assert "/gates/added | gate added" in stdout
    assert "gate verdict flipped" in (out / "diff.md").read_text()
    assert acceptance.read_json(out / "diff.json")["passed"] is False


def test_missing_case_is_reported(reports, capsys):
    out, _, _, write_run = reports
    write_run()
    assert acceptance.main(["diff", "--out", str(out)]) == 1
    assert f"{CASE} | / | case removed" in capsys.readouterr().out


def test_case_in_run_requires_registration(reports, capsys):
    out, _, actual, write_run = reports
    actual["case_id"] = "another/new-case"
    write_run(actual)
    assert acceptance.main(["diff", "--out", str(out)]) == 1
    assert "Unregistered case 'another/new-case'" in capsys.readouterr().err


def test_within_band_passes_and_update_prints_diff(reports, capsys):
    out, baseline_path, actual, write_run = reports
    actual["metrics"]["leftover_max_mm"] = 0.100001
    actual["metrics"]["point_count"] = 13
    write_run(actual)
    assert acceptance.main(["diff", "--out", str(out)]) == 0
    assert "/metrics/leftover_max_mm | metric | 0.1 | 0.100001 | 1e-06 | 1.8e-05 | PASS" in (
        capsys.readouterr().out
    )
    assert acceptance.read_json(baseline_path)["metrics"]["leftover_max_mm"] == 0.1

    assert acceptance.main(["update", "--out", str(out), "--case", CASE]) == 0
    stdout = capsys.readouterr().out
    assert stdout.index("/metrics/leftover_max_mm") < stdout.index("Updated")
    assert acceptance.read_json(baseline_path) == actual


def test_wall_time_and_memory_gate_only_with_same_machine_reference(reports, capsys):
    out, _, actual, write_run = reports
    write_run(actual)
    timing = {
        "tier": TIER, "machine": {"host": "fixture", "os": "darwin", "arch": "arm64"},
        "elapsed_s": 4, "peak_rss_bytes": 6, "cases": {CASE: {"sim_time_s": 3}},
    }
    acceptance.write_json(out / "timings.json", timing)
    reference = Path(out / "reference.json")
    acceptance.write_json(reference, timing | {"elapsed_s": 2, "peak_rss_bytes": 3})
    assert acceptance.main(["diff", "--out", str(out)]) == 0
    assert "ADVISORY" in capsys.readouterr().out
    assert acceptance.main(["diff", "--out", str(out), "--perf-reference", str(reference)]) == 1
    stdout = capsys.readouterr().out
    assert "/timing/elapsed_s | performance | 2 | 4 | 2 | 2 | FAIL" in stdout
    assert "/timing/peak_rss_bytes | performance | 3 | 6 | 3 | 3 | FAIL" in stdout
