import math
from pathlib import Path

import pytest

from mymill_feeds.profile_path_feed import select_helical_feed


@pytest.fixture
def native(monkeypatch):
    binary = Path(__file__).resolve().parents[1] / "target/release/chipwise-feeds-native"
    assert binary.is_file(), "Build the source-compatible native backend first"
    monkeypatch.setenv("FUSION_CAM_FEEDS_NATIVE", str(binary))
    monkeypatch.delenv("FUSION_CAM_FEEDS_NATIVE_SHA256", raising=False)
    monkeypatch.setenv("FUSION_CAM_FEEDS_BACKEND", "python")


def plan(diameters, pitch, **more):
    return select_helical_feed(feed_mm_min=1000, contour_diameters_mm=diameters,
        cutter_diameter_mm=6.35, side="internal", axial_pitch_mm_per_orbit=pitch,
        max_feed_mm_min=6500, **more)


def test_nonmonotone_3d_circle_set_controls_larger_diameter(native):
    result = plan([7, 12], 18)
    assert result["contour_diameter_mm"] == 12
    assert result["controlling_circle_index"] == 1
    expected = min(math.hypot(math.pi * (d - 6.35), 18) / (math.pi * d) * 1000 for d in (7, 12))
    assert result["tool_center_3d_feed_mm_min"] == pytest.approx(expected)
    assert max(result["contour_xy_feed_by_circle_mm_min"]) == pytest.approx(1000)
    assert all(value <= 1000 + 1e-8 for value in result["contour_xy_feed_by_circle_mm_min"])
    assert result["cutting_data_floor_scope"] == "modeled_reference_cut"


def test_zero_pitch_recovers_smallest_planar_internal_circle(native):
    result = plan([12, 7, 12], 0)
    assert result["contour_diameter_mm"] == 7
    assert result["candidate_contact_diameters_mm"] == [12, 7]
    assert result["tool_center_3d_feed_mm_min"] == pytest.approx(1000 * (7 - 6.35) / 7)


def test_external_circles_and_feed_cap_are_explicit(native):
    result = select_helical_feed(feed_mm_min=1000, contour_diameters_mm=[10, 9, 8],
        cutter_diameter_mm=3, side="external", axial_pitch_mm_per_orbit=2, max_feed_mm_min=1000)
    assert result["contour_diameter_mm"] == 10
    assert result["within_feed_limit"] is False
    assert result["tool_center_3d_feed_mm_min"] > 1000  # No silent clamp.
    assert all(value <= 1000 + 1e-8 for value in result["contour_xy_feed_by_circle_mm_min"])


@pytest.mark.parametrize("values", [[], [True], [0], [-1], [float("nan")]])
def test_invalid_contact_set_rejected_without_native(values):
    with pytest.raises(ValueError):
        plan(values, 1)
