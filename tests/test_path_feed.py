import math

import pytest

from mymill_feeds.path_feed import planar_circular_feed


def convert(**changes):
    args = dict(feed_mm_min=600, input_reference="contour", contour_diameter_mm=20,
                cutter_diameter_mm=10, side="internal", max_feed_mm_min=6000)
    return planar_circular_feed(**(args | changes))


@pytest.mark.parametrize("side,center_diameter,center_feed", [
    ("internal", 10, 300), ("external", 30, 900),
])
def test_contour_and_center_take_equal_time(side, center_diameter, center_feed):
    result = convert(side=side)
    assert result.tool_center_diameter_mm == center_diameter
    assert result.tool_center_feed_mm_min == center_feed
    assert math.pi * center_diameter / center_feed == pytest.approx(math.pi * 20 / 600)
    assert result.within_feed_limit


@pytest.mark.parametrize("side", ["internal", "external"])
def test_already_programmed_center_feed_is_not_corrected_twice(side):
    first = convert(side=side)
    second = convert(side=side, input_reference="tool_center", feed_mm_min=first.tool_center_feed_mm_min)
    assert second.tool_center_feed_mm_min == first.tool_center_feed_mm_min
    assert second.contour_feed_mm_min == pytest.approx(600)
    assert second.applied_multiplier == 1
    assert second.as_dict()["input_reference"] == "tool_center"


def test_external_correction_checks_final_feed_without_clamping():
    result = convert(side="external", max_feed_mm_min=700)
    assert not result.within_feed_limit
    assert result.tool_center_feed_mm_min == 900
    assert convert(side="external", max_feed_mm_min=900).within_feed_limit


@pytest.mark.parametrize("diameter", [10, 9])
def test_internal_cutter_must_fit_contour(diameter):
    with pytest.raises(ValueError, match="exceed"):
        convert(contour_diameter_mm=diameter)


@pytest.mark.parametrize("field", ["feed_mm_min", "contour_diameter_mm", "cutter_diameter_mm", "max_feed_mm_min"])
@pytest.mark.parametrize("value", [0, -1, float("nan"), float("inf"), True])
def test_rejects_nonphysical_inputs(field, value):
    with pytest.raises(ValueError, match="finite and positive"):
        convert(**{field: value})


@pytest.mark.parametrize("field,value", [("side", "inside"), ("input_reference", "auto")])
def test_feed_convention_must_be_explicit(field, value):
    with pytest.raises(ValueError):
        convert(**{field: value})


def test_large_contour_approaches_straight_feed():
    result = convert(contour_diameter_mm=1e9)
    assert result.tool_center_feed_mm_min == pytest.approx(600, rel=1e-7)


def test_overflow_is_rejected():
    with pytest.raises(ValueError, match="numeric range"):
        convert(side="external", contour_diameter_mm=1e308, cutter_diameter_mm=1e308)
