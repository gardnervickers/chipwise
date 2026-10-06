import json
import math

import pytest

from mymill_feeds.ramp_feed import select_ramp_feed


def ramp(**overrides):
    args = dict(cutting_feed_ceiling_mm_min=250., axial_feed_ceiling_mm_min=75.,
                ramp_angle_deg=1.5, machine_feed_ceiling_mm_min=1000.)
    return select_ramp_feed(**(args | overrides))


def test_shallow_ramp_uses_cutting_feed_not_plunge():
    result = ramp()
    assert result.path_feed_mm_min == 250
    assert result.axial_feed_mm_min == pytest.approx(6.544237)
    assert result.limiting_factors == ("cutting",)
    assert not result.entry_load_validated
    assert not result.tool_angle_limit_checked
    json.dumps(result.as_dict(), allow_nan=False)


def test_axial_ceiling_independently_limits_steeper_ramp():
    result = ramp(ramp_angle_deg=30)
    assert result.path_feed_mm_min == pytest.approx(150)
    assert result.axial_feed_mm_min == pytest.approx(75)
    assert result.limiting_factors == ("axial",)
    assert result.cutting_feed_ratio == pytest.approx(.6)


def test_machine_and_tool_caps_and_ties():
    result = ramp(machine_feed_ceiling_mm_min=100, tool_feed_ceiling_mm_min=100)
    assert result.path_feed_mm_min == 100
    assert result.limiting_factors == ("machine", "tool")


def test_zero_angle_and_tool_angle_boundary():
    assert ramp(ramp_angle_deg=0).axial_feed_mm_min == 0
    assert ramp(tool_max_ramp_angle_deg=1.5).tool_angle_limit_checked
    with pytest.raises(ValueError, match="exceeds"):
        ramp(tool_max_ramp_angle_deg=1)


@pytest.mark.parametrize("angle", [-1, 90, math.inf, math.nan, True])
def test_invalid_ramp_angle(angle):
    with pytest.raises(ValueError):
        ramp(ramp_angle_deg=angle)


@pytest.mark.parametrize("key", ["cutting_feed_ceiling_mm_min", "axial_feed_ceiling_mm_min",
                                 "machine_feed_ceiling_mm_min", "tool_feed_ceiling_mm_min"])
@pytest.mark.parametrize("value", [0, -1, math.inf, math.nan, True])
def test_invalid_feed_ceiling(key, value):
    with pytest.raises(ValueError):
        ramp(**{key: value})


def test_live_bore_geometry_uses_corrected_feed_once():
    from mymill_feeds.path_feed import helical_circular_feed
    helix = helical_circular_feed(feed_mm_min=497.312156, input_reference="contour_xy",
        contour_diameter_mm=12.4127, cutter_diameter_mm=6.35, side="internal",
        axial_pitch_mm_per_orbit=.5, max_feed_mm_min=1000)
    angle = math.degrees(math.atan(.5 / (math.pi * helix.tool_center_diameter_mm)))
    result = ramp(cutting_feed_ceiling_mm_min=helix.tool_center_3d_feed_mm_min,
                  axial_feed_ceiling_mm_min=74.596823, ramp_angle_deg=angle)
    assert result.path_feed_mm_min == pytest.approx(242.984454)
    assert result.axial_feed_mm_min == pytest.approx(497.312156 * .5 / (math.pi * 12.4127))
    assert result.path_feed_mm_min > 74.596823


@pytest.mark.parametrize("angle", [0, -1, 90, math.inf, math.nan, True])
def test_invalid_tool_angle_limit(angle):
    with pytest.raises(ValueError):
        ramp(tool_max_ramp_angle_deg=angle)



def estimate(**overrides):
    from mymill_feeds.ramp_feed import estimate_shallow_ramp_feed
    args = dict(slotting_feed_mm_min=250., ramp_capable=True, ramp_angle_deg=1.5,
                axial_feed_ceiling_mm_min=75., machine_feed_ceiling_mm_min=1000.)
    return estimate_shallow_ramp_feed(**(args | overrides))


def test_estimate_keeps_reference_and_distinguishes_policy_from_validation():
    result = estimate()
    assert result.path_feed_mm_min == 125
    assert result.path_feed_mm_min > 75
    assert result.cutting_feed_ratio == .5
    assert result.slotting_feed_reference_mm_min == 250
    assert result.slotting_feed_fraction == .5
    assert result.ramp_capability_confirmed
    assert result.basis == "half_slotting_feed_heuristic"
    assert not result.entry_load_validated
    assert not result.tool_angle_limit_checked
    json.dumps(result.as_dict(), allow_nan=False)


@pytest.mark.parametrize("capable", [None, False, 1, "true"])
def test_estimate_requires_explicit_ramp_capability(capable):
    with pytest.raises(ValueError, match="preserve source"):
        estimate(ramp_capable=capable)


@pytest.mark.parametrize("angle", [0, -1, 3.01, 90, math.nan, math.inf, True])
def test_estimate_rejects_unknown_or_nonshallow_geometry(angle):
    with pytest.raises(ValueError, match="preserve source"):
        estimate(ramp_angle_deg=angle)


def test_estimate_caps_do_not_force_feed_above_plunge():
    result = estimate(ramp_angle_deg=3, axial_feed_ceiling_mm_min=1)
    assert result.axial_feed_mm_min == pytest.approx(1)
    assert result.path_feed_mm_min == pytest.approx(1 / math.sin(math.radians(3)))
    assert result.cutting_feed_ratio < .5
    assert result.limiting_factors == ("axial",)
    assert estimate(tool_feed_ceiling_mm_min=50).path_feed_mm_min == 50
    assert estimate(machine_feed_ceiling_mm_min=40).path_feed_mm_min == 40
    with pytest.raises(ValueError, match="exceeds"):
        estimate(tool_max_ramp_angle_deg=1)


@pytest.mark.parametrize("value", [0, -1, math.nan, math.inf, True])
def test_estimate_invalid_slotting_reference(value):
    with pytest.raises(ValueError):
        estimate(slotting_feed_mm_min=value)
