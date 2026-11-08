"""Roughing holds tool deflection to 4x the tool's limit and warns above 2x."""
import copy
from dataclasses import replace

import pytest

from mymill_feeds.calculator import calculate
from mymill_feeds.engine import evaluate_cut
from mymill_feeds.models import (
    ROUGHING_DEFLECTION_SCALE, CutConstraints, Range, RecommendationRequest, StrategyProfile, ToolProfile,
)
from mymill_feeds.panel_cli import calculate_operation
from mymill_feeds.profiles import load_machine_profile, load_material_profile, load_strategy_profile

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


def test_roughing_profiles_allow_four_times_the_tool_limit():
    for name in ("adaptive_roughing", "standard", "slotting", "facing"):
        assert load_strategy_profile(name).resolved_deflection_scale == 4.0, name
    for name in ("profile_finishing", "pocket_finishing"):
        assert load_strategy_profile(name).resolved_deflection_scale == 1.0, name
    # A profile that leaves the scale out infers it from its deflection policy.
    assert StrategyProfile(name="my_roughing").resolved_deflection_scale == ROUGHING_DEFLECTION_SCALE
    assert StrategyProfile(name="my_finishing").resolved_deflection_scale == 1.0
    assert StrategyProfile(name="my_roughing", deflection_scale=6.0).resolved_deflection_scale == 6.0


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


def test_a_tighter_catalog_limit_tightens_the_cap():
    # Gardner's catalog gives this end mill 0.015 mm, so roughing allows 0.06 mm.
    tool = ToolProfile(name="1/8 HSS", family="flat_endmill", tool_material="hss", diameter_mm=3.175, flutes=2,
                       stickout_mm=18.0, flute_length_mm=12.0, helix_angle_deg=30.0, max_deflection_mm=0.015)
    outcome = calculate(load_machine_profile("mymill"), tool, load_material_profile("a36_hot_rolled"),
                        load_strategy_profile("adaptive_roughing"), doc_mm=Range.fixed(3.0), woc_mm=Range.fixed(0.4),
                        restarts=8)
    assert outcome.request.constraints.max_deflection_mm == pytest.approx(0.06)
    assert outcome.result is None and "deflection_max" in outcome.best_attempt.violations


def test_light_carbide_adaptive_in_6061_is_unchanged():
    result = calculate_operation(adaptive(TIGER, "aluminum", 6.35, 0.635))
    assert result["result"]["feed_mm_min"] == pytest.approx(1302, rel=0.01)
    assert result["result"]["deflection_mm"] == pytest.approx(0.008, rel=0.05)
    assert not any("stock for finishing" in warning for warning in result["warnings"])


def test_report_policy_enforces_only_an_explicit_cap():
    tool = ToolProfile(name="e", tool_material="carbide", diameter_mm=6.35, flutes=3, stickout_mm=28, flute_length_mm=26)
    constraints = CutConstraints(doc_mm=Range.fixed(12), woc_mm=Range.fixed(2.2), surface_speed_m_min=Range.fixed(60),
                                 chipload_mm=Range.fixed(.06), adaptive=True, deflection_policy="report")
    request = RecommendationRequest(machine=load_machine_profile("pm728vt"), tool=tool,
                                    material=load_material_profile("aluminum"), constraints=constraints)
    point = dict(surface_speed_m_min=60, chipload_mm=.06, woc_mm=2.2, doc_mm=12)
    free = evaluate_cut(request, **point)
    assert "deflection_max" not in free.violations and free.deflection_mm > tool.max_deflection_mm
    capped = evaluate_cut(replace(request, constraints=replace(constraints, max_deflection_mm=free.deflection_mm / 2)),
                          **point)
    assert "deflection_max" in capped.violations
