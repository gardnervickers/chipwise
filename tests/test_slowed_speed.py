"""A spindle that cannot reach catalog speed may slow to its peak-torque RPM, but only when it must."""
import copy
from dataclasses import replace

import pytest

from mymill_feeds.calculator import calculate, slowed_surface_speed
from mymill_feeds.models import Range, SpindleRange, ToolProfile
from mymill_feeds.panel_cli import calculate_operation
from mymill_feeds.profiles import load_machine_profile, load_material_profile, load_strategy_profile

KODIAK_3_8 = {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
              "geometry": {"DC": 9.525, "NOF": 3, "LCF": 22.2, "LB": 30.0, "helix_angle": 45.0}}
TOOL = ToolProfile(name="3/8 carbide", family="flat_endmill", tool_material="carbide", diameter_mm=9.525,
                   flutes=3, stickout_mm=30.0, flute_length_mm=22.2, helix_angle_deg=45.0)


def adaptive(aggressiveness):
    return {"strategy": "adaptive2d", "aggressiveness": aggressiveness, "material": "aluminum",
            "machine_profile": "mymill", "machine_limits": {}, "operation_context": {"maximum_load_mm":1.43},
            "tool": copy.deepcopy(KODIAK_3_8), "max_doc_mm": 19.05, "max_woc_mm": 9.525,
            "operation_engagement": {"doc_mm": 19.05, "woc_mm": 1.43}}


def test_range_reaches_down_to_the_peak_torque_rpm_only_above_reach():
    machine = load_machine_profile("mymill")
    slowed = slowed_surface_speed(Range(300.0, 600.0), TOOL, machine)
    assert slowed.minimum == pytest.approx(3.14159265 * 9.525 * 3500 / 1000)
    assert slowed.maximum == pytest.approx(3.14159265 * 9.525 * 4250 / 1000)
    assert slowed_surface_speed(Range(40.0, 100.0), TOOL, machine) is None
    constant_torque = replace(machine, peak_torque_rpm=4250)
    assert slowed_surface_speed(Range(300.0, 600.0), TOOL, constant_torque) is None
    belts = replace(machine, speed_ranges=(SpindleRange("low", 300, 1500, 600), SpindleRange("high", 1000, 4250, 3500)))
    assert slowed_surface_speed(Range(300.0, 600.0), TOOL, belts).minimum == pytest.approx(3.14159265 * 9.525 * 600 / 1000)


def test_torque_bound_adaptive_in_6061_slows_to_3500_rpm_instead_of_failing():
    result = calculate_operation(adaptive(50))
    assert result["result"]["rpm"] == pytest.approx(3500, rel=0.01)
    assert result["result"]["feed_mm_min"] == pytest.approx(1142, rel=0.02)
    assert any("may drop to 3500 rpm" in warning for warning in result["warnings"])


def test_cut_that_fits_at_top_speed_is_unchanged():
    result = calculate_operation(adaptive(100))
    assert result["result"]["rpm"] == pytest.approx(4250)
    assert not any("may drop to" in warning for warning in result["warnings"])


def test_calculate_retries_slower_when_the_limited_range_fails():
    machine = load_machine_profile("mymill")
    machine = replace(machine, power_scale=machine.power_scale * 0.75, torque_scale=machine.torque_scale * 0.75)
    outcome = calculate(machine, TOOL, load_material_profile("aluminum"), load_strategy_profile("adaptive_roughing"),
                        doc_mm=Range.fixed(19.05), woc_mm=Range.fixed(1.43), chipload=Range(0.066, 0.092), restarts=8)
    assert outcome.result is not None
    assert 3500 * 0.99 <= outcome.result.rpm < 4250
    assert any("may drop to 3500 rpm" in warning for warning in outcome.warnings)
