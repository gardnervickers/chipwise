"""The intensity slider also moves the deflection allowance: 0.75x at 0, 1x at 50, 1.25x at 100."""
import pytest

from mymill_feeds.panel_cli import calculate_operation, deflection_intensity_scale
from test_roughing_deflection import HSS_1_8, PALETTE_LIMIT, adaptive


def test_the_scale_is_centred_on_today_at_fifty():
    assert deflection_intensity_scale(0) == pytest.approx(.75)
    assert deflection_intensity_scale(50) == 1.0
    assert deflection_intensity_scale(100) == pytest.approx(1.25)


@pytest.mark.parametrize("level", [0, 50, 100])
def test_roughing_cap_follows_the_intensity(level):
    request = adaptive(HSS_1_8, "a36_hot_rolled", 3.0, 0.25)
    request["aggressiveness"] = level
    result = calculate_operation(request)
    cap = 4 * PALETTE_LIMIT * deflection_intensity_scale(level)
    assert result["result"]["recommendation_diagnostics"]["limits"]["deflection"]["upper"] == pytest.approx(cap)
    assert result["result"]["deflection_mm"] <= cap * (1 + 1e-6)
    assert any(f"within {4 * deflection_intensity_scale(level):g}x the tool's limit" in w for w in result["warnings"])


def test_a_cut_too_heavy_for_its_intensity_says_raising_it_helps():
    request = adaptive(HSS_1_8, "a36_hot_rolled", 3.0, 0.8)
    request["aggressiveness"] = 20
    with pytest.raises(ValueError, match=r"raise the intensity \(it allows 1\.47x this deflection at 100\)"):
        calculate_operation(request)


def test_light_refuses_an_engagement_that_fits_at_fifty():
    request = adaptive(HSS_1_8, "a36_hot_rolled", 3.0, 0.4)
    assert calculate_operation(request)["ok"]
    request["aggressiveness"] = 0
    with pytest.raises(ValueError, match=r"past roughing's 0\.076 mm \(3x the tool's 0\.025 mm limit\)"):
        calculate_operation(request)
