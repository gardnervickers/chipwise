"""Drilling works in every material, and a drill that is too much for the spindle says why."""
import copy
from dataclasses import replace
from pathlib import Path

import pytest
import yaml

from mymill_feeds.calculator import calculate
from mymill_feeds.cutting_speed import resolve_automatic_surface_speed
from mymill_feeds.models import Range, ToolProfile
from mymill_feeds.panel_cli import calculate_operation, drill_feed_floor
from mymill_feeds.profiles import clear_profile_cache, load_machine_profile, load_material_profile, load_strategy_profile

DATA = Path(__file__).parent.parent / "mymill_feeds"
TABLE = yaml.safe_load((DATA / "data" / "generic_drilling_speeds.yaml").read_text())
MATERIALS = sorted(path.stem for path in (DATA / "profiles" / "materials").glob("*.yaml"))


def drill(diameter, tool_material="hss"):
    return {"type": "drill", "BMC": tool_material, "unit": "millimeters",
            "geometry": {"DC": diameter, "NOF": 2, "LCF": 8 * diameter, "LB": 10 * diameter}}


def request(material, diameter=6.0, feed_per_rev=0.10, tool_material="hss", aggressiveness=50):
    return {"strategy": "drill", "aggressiveness": aggressiveness, "material": material,
            "machine_profile": "mymill", "machine_limits": {}, "tool": copy.deepcopy(drill(diameter, tool_material)),
            "drill_feed_per_rev_mm": feed_per_rev, "operation_context": {"cycle_type": "chip-breaking"}}


def test_every_material_profile_has_a_drilling_row_for_each_tool_material_it_cuts():
    for name in MATERIALS:
        assert set(load_material_profile(name).tooling) == set(TABLE["materials"][name]), name


@pytest.mark.parametrize("material", [name for name in MATERIALS if "hss" in TABLE["materials"][name]])
def test_six_mm_hss_drill_solves_in_every_material(material):
    if material == "stainless_steel":
        # The corrected stainless profile needs more torque than intensity 50 allows.
        with pytest.raises(ValueError, match="raise the intensity to at least 83"):
            calculate_operation(request(material))
        assert calculate_operation(request(material, aggressiveness=100))["result"]["valid"]
        return
    result = calculate_operation(request(material))
    assert result["result"]["valid"]
    assert result["speed_resolution"]["source"] == "generic_drilling"


def test_hss_drill_in_high_silicon_aluminum_is_told_to_use_carbide():
    with pytest.raises(ValueError, match="no HSS cutting data for aluminum_cast_high_silicon.*Use a carbide drill"):
        calculate_operation(request("aluminum_cast_high_silicon"))
    result = calculate_operation(request("aluminum_cast_high_silicon", tool_material="carbide"))
    assert result["result"]["valid"]
    assert any("two thirds of the wrought-aluminum speed" in warning for warning in result["warnings"])


def test_rows_name_the_table_they_come_from():
    machine, strategy = load_machine_profile("mymill"), load_strategy_profile("standard")
    tool = ToolProfile(name="6 mm", family="drill", tool_material="hss", diameter_mm=6.0, flutes=2, stickout_mm=60.0)
    titanium = resolve_automatic_surface_speed(machine, tool, load_material_profile("titanium"), strategy)
    assert titanium.reference_urls == ("https://www.redlinetools.com/customer/docs/RedLineToolsDrillsTechInfo.pdf",)
    assert any("start alloys at the low end" in warning for warning in titanium.warnings)
    carbide = resolve_automatic_surface_speed(machine, replace(tool, tool_material="carbide"),
                                              load_material_profile("aluminum"), strategy)
    assert carbide.reference_urls == ("https://www.redlinetools.com/customer/docs/RedLineToolsDrillsTechInfo.pdf",)


@pytest.mark.parametrize("diameter,tool_material", [(1.0, "hss"), (2.0, "hss"), (2.0, "carbide")])
def test_small_drill_runs_at_the_spindles_top_speed(diameter, tool_material):
    # Its drilling speed is past the spindle's reach, so it is held at the top
    # RPM, which converts back to an RPM a rounding error past 4250.
    result = calculate_operation(request("aluminum", diameter=diameter, feed_per_rev=0.03, tool_material=tool_material))
    assert result["result"]["valid"] and result["preset"]["spindle_speed_rpm"] == 4250
    machine, strategy = load_machine_profile("mymill"), load_strategy_profile("standard")
    tool = ToolProfile(name="small", family="drill", tool_material=tool_material, diameter_mm=diameter, flutes=2,
                       stickout_mm=30.0)
    outcome = calculate(machine, tool, load_material_profile("aluminum"), strategy, doc_mm=Range.fixed(2 * diameter),
                        woc_mm=Range.fixed(diameter), restarts=4)
    assert outcome.error is None and outcome.result.rpm == 4250


def test_feed_floor_is_a_two_hundredths_chip_per_lip():
    tool = ToolProfile(name="10 mm", family="drill", tool_material="hss", diameter_mm=10.0, flutes=2, stickout_mm=90.0)
    assert drill_feed_floor(tool) == pytest.approx(0.0467, abs=1e-4)
    assert drill_feed_floor(replace(tool, included_angle_deg=140.0)) == pytest.approx(0.04 / 0.9397, rel=1e-3)


def test_ten_mm_hss_drill_in_6061_slows_its_feed_instead_of_failing():
    result = calculate_operation(request("aluminum", diameter=10.0, feed_per_rev=0.18))
    feed_per_rev = result["preset"]["feed_per_revolution_mm"]
    assert 0.0467 - 1e-6 <= feed_per_rev < 0.09
    assert any("below half the operation's 0.180 mm/rev" in warning for warning in result["warnings"])


def test_eight_mm_hss_drill_in_a36_names_the_torque_shortfall():
    with pytest.raises(ValueError) as error:
        calculate_operation(request("a36_hot_rolled", diameter=8.0, feed_per_rev=0.12))
    message = str(error.value)
    assert "This 8 mm drill needs about 1.8" in message
    assert "1.37 N m" in message
    assert "drill a 3.9-6.8 mm pilot hole first and open it up with this drill" in message
    assert "raise the intensity to at least 9" in message


def test_drill_too_big_for_the_minimum_rpm_says_by_how_much():
    # The table speed is never raised to meet the spindle's minimum RPM.
    with pytest.raises(ValueError, match="10 mm HSS drill in stainless_steel should turn at most 227 rpm "
                                         r"\(7.1 m/min\), but the spindle's minimum is 300 rpm, 32% faster.*carbide drill"):
        calculate_operation(request("stainless_steel", diameter=10.0))
    # A cutting speed entered by hand is accepted; this drill then fails on torque instead.
    explicit = request("stainless_steel", diameter=10.0)
    explicit["surface_speed_m_min"] = {"minimum": 9.0, "maximum": 10.0}
    with pytest.raises(ValueError, match="This 10 mm drill needs about"):
        calculate_operation(explicit)
    machine, strategy = load_machine_profile("mymill"), load_strategy_profile("standard")
    tool = ToolProfile(name="16 mm", family="drill", tool_material="hss", diameter_mm=16.0, flutes=2, stickout_mm=140.0)
    outcome = calculate(machine, tool, load_material_profile("stainless_steel"), strategy,
                        doc_mm=Range.fixed(32.0), woc_mm=Range.fixed(16.0), chipload=Range(0.05, 0.1), restarts=4)
    assert outcome.result is None
    assert "minimum is 300 rpm" in outcome.error


def test_material_without_a_drilling_row_uses_its_milling_range_with_a_warning(monkeypatch, tmp_path):
    clear_profile_cache()
    fixture = Path(__file__).parent / "fixtures" / "mill-config" / "mymill_feeds" / "profiles" / "machines" / "mymill.yaml"
    profiles = tmp_path / "mymill_feeds" / "profiles"
    (profiles / "machines").mkdir(parents=True)
    (profiles / "machines" / "mymill.yaml").write_text(fixture.read_text())
    (profiles / "materials").mkdir()
    (profiles / "materials" / "test_alloy.yaml").write_text(
        (DATA / "profiles" / "materials" / "brass.yaml").read_text().replace("name: brass", "name: test_alloy"))
    monkeypatch.setenv("FUSION_CAM_CONFIG_ROOT", str(tmp_path))
    try:
        result = calculate_operation(request("test_alloy"))
    finally:
        clear_profile_cache()
    assert result["result"]["valid"]
    assert result["speed_resolution"]["source"] == "milling_profile_fallback"
    assert any("no row for test_alloy with HSS drills" in warning for warning in result["warnings"])
