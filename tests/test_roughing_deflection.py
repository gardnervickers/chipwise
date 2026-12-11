"""Roughing caps and warning messages shown by the palette."""
import copy

import pytest

from mymill_feeds.panel_cli import calculate_operation

HSS_1_8 = {"type": "flat end mill", "BMC": "hss", "unit": "millimeters",
           "geometry": {"DC": 3.175, "NOF": 2, "LCF": 12.0, "LB": 18.0, "helix_angle": 30.0}}
TIGER = {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
         "geometry": {"DC": 6.35, "NOF": 3, "LCF": 19.05, "LB": 20.0, "helix_angle": 45.0}}
# Fusion tools carry no deflection limit, so the palette uses the 0.0254 mm default.
PALETTE_LIMIT = 0.0254


def adaptive(tool, material, doc, woc):
    return {"strategy": "adaptive2d", "aggressiveness": 50, "material": material, "machine_profile": "mymill",
            "machine_limits": {}, "operation_context": {"maximum_load_mm":woc}, "tool": copy.deepcopy(tool), "max_doc_mm": doc,
            "max_woc_mm": tool["geometry"]["DC"], "operation_engagement": {"doc_mm": doc, "woc_mm": woc}}


def test_eighth_inch_hss_in_a36_is_held_to_four_times_its_limit_with_a_warning():
    result = calculate_operation(adaptive(HSS_1_8, "a36_hot_rolled", 3.0, 0.4))
    cut = result["result"]
    # It deflected 0.128 mm at 71 mm/min before the cap.
    assert 2 * PALETTE_LIMIT < cut["deflection_mm"] <= 4 * PALETTE_LIMIT * (1 + 1e-6)
    assert cut["feed_mm_min"] == pytest.approx(56, rel=0.05)
    assert cut["recommendation_diagnostics"]["limits"]["deflection"]["upper"] == pytest.approx(4 * PALETTE_LIMIT)
    assert any("Leave at least that much stock for finishing" in warning for warning in result["warnings"])


def test_heavier_roughing_engagement_is_asked_to_come_down():
    with pytest.raises(ValueError, match=r"past roughing's 0.102 mm \(4x the tool's 0.025 mm limit\)\. "
                                         "To cut it: reduce the operation's stepdown or optimal load"):
        calculate_operation(adaptive(HSS_1_8, "a36_hot_rolled", 3.0, 0.8))


def test_light_carbide_adaptive_in_6061_is_unchanged():
    result = calculate_operation(adaptive(TIGER, "aluminum", 6.35, 0.635))
    assert result["result"]["feed_mm_min"] == pytest.approx(1302, rel=0.01)
    assert result["result"]["deflection_mm"] == pytest.approx(0.008, rel=0.05)
    assert not any("stock for finishing" in warning for warning in result["warnings"])
