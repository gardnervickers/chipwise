import math

import pytest

from mymill_feeds.path_feed import helical_circular_feed, planar_circular_feed


def convert(**changes):
    return helical_circular_feed(**(dict(
        feed_mm_min=500, input_reference="tool_center_3d",
        contour_diameter_mm=30 / math.pi + 10, cutter_diameter_mm=10,
        side="internal", axial_pitch_mm_per_orbit=40, max_feed_mm_min=500,
        max_axial_feed_mm_min=400,
    ) | changes))


def test_known_three_four_five_helix():
    result = convert()
    assert result.tool_center_xy_feed_mm_min == pytest.approx(300)
    assert result.axial_feed_mm_min == pytest.approx(400)
    assert result.tool_center_3d_feed_mm_min == 500
    assert result.orbit_time_min == pytest.approx(0.1)
    assert result.applied_multiplier == 1
    assert result.within_feed_limit and result.within_axial_feed_limit
    assert result.as_dict()["input_reference"] == "tool_center_3d"


@pytest.mark.parametrize("side", ["internal", "external"])
@pytest.mark.parametrize("reference", ["contour_xy", "contour_3d", "tool_center_xy", "tool_center_3d"])
def test_round_trip_preserves_same_motion_for_every_reference(side, reference):
    first = convert(side=side)
    second = convert(side=side, input_reference=reference,
                     feed_mm_min=getattr(first, reference + "_feed_mm_min"))
    assert second.tool_center_3d_feed_mm_min == pytest.approx(500)
    assert second.axial_feed_mm_min == pytest.approx(first.axial_feed_mm_min)
    assert math.hypot(second.tool_center_xy_feed_mm_min, second.axial_feed_mm_min) == pytest.approx(500)
    assert math.hypot(second.contour_xy_feed_mm_min, second.axial_feed_mm_min) == pytest.approx(second.contour_3d_feed_mm_min)


@pytest.mark.parametrize("side", ["internal", "external"])
@pytest.mark.parametrize("reference", ["contour", "tool_center"])
def test_zero_pitch_reduces_to_planar(side, reference):
    planar = planar_circular_feed(feed_mm_min=500, input_reference=reference,
        contour_diameter_mm=20, cutter_diameter_mm=10, side=side, max_feed_mm_min=1000)
    for suffix in ("xy", "3d"):
        result = convert(contour_diameter_mm=20, side=side, axial_pitch_mm_per_orbit=0,
                         input_reference=reference + "_" + suffix)
        assert result.tool_center_3d_feed_mm_min == pytest.approx(planar.tool_center_feed_mm_min)
        assert result.contour_xy_feed_mm_min == pytest.approx(planar.contour_feed_mm_min)
        assert result.axial_feed_mm_min == 0


def test_direction_and_independent_caps_without_clamping():
    result = convert(axial_pitch_mm_per_orbit=-40, max_feed_mm_min=499,
                     max_axial_feed_mm_min=399)
    assert result.axial_feed_mm_min == pytest.approx(-400)
    assert result.tool_center_3d_feed_mm_min == 500
    assert not result.within_feed_limit and not result.within_axial_feed_limit
    assert convert(max_axial_feed_mm_min=None).within_axial_feed_limit is None
    assert convert(max_axial_feed_mm_min=399).within_feed_limit
    assert convert(max_feed_mm_min=499).within_axial_feed_limit


@pytest.mark.parametrize("changes", [
    {"input_reference": "auto"}, {"axial_pitch_mm_per_orbit": True},
    {"axial_pitch_mm_per_orbit": float("nan")}, {"axial_pitch_mm_per_orbit": float("inf")},
    {"max_axial_feed_mm_min": 0}, {"max_axial_feed_mm_min": -1},
    {"max_axial_feed_mm_min": True}, {"max_axial_feed_mm_min": float("inf")},
    {"contour_diameter_mm": 10}, {"feed_mm_min": 0}, {"side": "inside"},
    {"max_feed_mm_min": -1}, {"cutter_diameter_mm": float("nan")},
    {"contour_diameter_mm": 1e308},
    {"feed_mm_min": 5e-324},
])
def test_invalid_or_unrepresentable_inputs(changes):
    with pytest.raises(ValueError):
        convert(**changes)
