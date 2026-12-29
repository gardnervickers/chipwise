"""The advisory report must preserve missing evidence and benchmark identity."""
from copy import deepcopy
import io

import pytest

from scripts.quality_bench import BASELINE, compare, read_json, run, timing_csv


def snapshot():
    return {"schema": 1, "build": {"collection_head": "ab", "binary_sha256": "cd",
            "profile": "ci", "platform": "NixOS/x86_64", "rayon_threads": 2},
            "cases": {"case": {"inputs": {"step": {"sha256": "step"}, "job": {"sha256": "job"}},
            "report": {"wall_s": {}, "decisions": [{"setup": "top", "eligible": True,
                "operations": [{"id": "op", "requested": True, "planned": True, "emitted": True}]}],
                "setups": [{"id": "top", "pitch": [1, 1, 1], "timing": "feed", "tolerance_mm": 0.1,
                    "transferred": False, "program": "nc", "ops": [{"id": "op", "name": "Finish floor"}],
                    "observation": {"cycle_s": 3, "cut": {"finishing": {"cut_s": 2, "air_mm": 0}},
                                    "cut_by_operation": {"op": {"cut_s": 2, "air_mm": 0}}}}]}}}}


def test_compare_shows_missing_as_unmeasured_and_names_changed_operation():
    a = snapshot()
    b = deepcopy(a)
    setup = b["cases"]["case"]["report"]["setups"][0]
    del setup["observation"]["cut"]["finishing"]["air_mm"]
    del setup["observation"]["cut_by_operation"]["op"]["air_mm"]
    out = io.StringIO()
    compare(a, b, out)
    assert "finishing · " in out.getvalue()
    assert "**Finish floor** · " in out.getvalue()
    assert "air mm 0.00 → unmeasured" in out.getvalue()


def test_input_drift_requires_an_explicit_experiment_and_unchanged_step():
    a = snapshot()
    b = deepcopy(a)
    inputs = b["cases"]["case"]["inputs"]
    inputs["job"]["sha256"] = "edited"
    with pytest.raises(ValueError, match="saved job differs"):
        compare(a, b, io.StringIO())
    out = io.StringIO()
    compare(a, b, out, allow_job_change=True)
    assert "saved job changed" in out.getvalue()
    inputs["step"]["sha256"] = "other part"
    with pytest.raises(ValueError, match="STEP differs"):
        compare(a, b, io.StringIO(), allow_job_change=True)


def test_compare_refuses_missing_case():
    b = snapshot()
    b["cases"] = {}
    with pytest.raises(ValueError, match="same cases"):
        compare(snapshot(), b, io.StringIO())


def test_collection_refuses_to_reuse_an_existing_directory(tmp_path):
    report = tmp_path / "baseline.json"
    report.write_text("sentinel")
    with pytest.raises(FileExistsError):
        run(tmp_path)
    assert report.read_text() == "sentinel"


def test_skipped_replay_cannot_qualify_timing_csv():
    data = snapshot()
    report = data["cases"]["case"]["report"]
    report["setups"][0]["observation"] = None
    report["wall_s"] = dict.fromkeys(("import", "plan", "verify", "post", "observation"), 1)
    stream = io.StringIO()
    timing_csv(data, stream)
    assert stream.getvalue().splitlines()[-1] == "case,1,1,1,1,1,,False"


def bracket_setup(snapshot):
    return snapshot["cases"]["bracket-indexed"]["report"]["setups"][0]


def with_historical_bracket_air(snapshot):
    """Restore the observed air cues from the pre-trimming indexed job."""
    historic = deepcopy(snapshot)
    setup = bracket_setup(historic)
    observation = setup["observation"]
    observation["air_intervals"]["count"] = 2
    observation["cut"]["facing"].update(air_mm=291.6, air_s=29.18)
    rows = {"Face top": (38, [73.1, 44.15, 25.0]), "Face back": (64, [73.1, 40.0, -6.273])}
    for index, op in enumerate(setup["ops"]):
        line, start = rows[op["name"]]
        observation["cut_by_operation"][op["id"]].update(
            air_mm=145.8, air_s=14.59,
            largest_air_row={"line": line, "op": index, "length_mm": 145.8, "start": start},
        )
    return historic


def test_indexed_bracket_reports_return_of_the_historical_air_passes():
    baseline = read_json(BASELINE)
    out = io.StringIO()
    compare(baseline, with_historical_bracket_air(baseline), out)
    score = out.getvalue()
    assert "Whole-air intervals** · 0 → 2" in score
    assert "air mm 0.00 → 291.60" in score
    for name in ("Face top", "Face back"):
        assert f"**{name}** · air mm 0.00 → 145.80" in score


def test_indexed_bracket_reports_physical_witness_shift_with_equal_cut_totals():
    fixture = read_json(BASELINE.with_name("bracket-indexed.job.json"))
    assert fixture["setups"][0]["origin"] == {"reference": "part", "xy": "center", "z": "top"}
    assert fixture["post_options"]["g28"] is True

    baseline = with_historical_bracket_air(read_json(BASELINE))
    candidate = deepcopy(baseline)
    setup = bracket_setup(candidate)
    side = next(op for op in setup["ops"] if op["name"] == "Face back")
    row = setup["observation"]["cut_by_operation"][side["id"]]["largest_air_row"]
    row["start"][1] += 0.4
    out = io.StringIO()
    compare(baseline, candidate, out)
    line = next(line for line in out.getvalue().splitlines() if line.startswith("- **Face back**"))
    assert "longest air row start in model mm" in line
    assert ", 40.000," in line and ", 40.400," in line
