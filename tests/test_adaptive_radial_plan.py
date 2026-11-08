import math

import pytest

from mymill_feeds.adaptive_plan import plan_adaptive_engagement


def plan(**changes):
    return plan_adaptive_engagement(**{
        "cutter_diameter_mm": 6.35,
        "source_nominal_woc_mm": 3.543122,
        "source_peak_woc_mm": 3.8974342,
        "max_woc_mm": 6.35,
        **changes,
    })


def test_missing_policy_preserves_existing_peak_and_payload_contract():
    p = plan()
    assert p.policy == "preserve" and p.peak_woc_mm.is_fixed
    assert p.selected(3.8974342) == {
        "radial_controls": "preserve", "nominal_woc_mm": 3.543122,
        "modeled_peak_woc_mm": 3.8974342,
    }


def test_top_roughing_prefers_lighter_nominal_band_with_its_existing_deviation_ratio():
    p = plan(policy="depth_first")
    assert p.source_deviation_ratio == pytest.approx(.1)
    assert p.peak_woc_mm.minimum == pytest.approx(.05 * 6.35 * 1.1)
    assert p.peak_woc_mm.maximum == pytest.approx(.25 * 6.35 * 1.1)
    selected = p.selected(p.peak_woc_mm.maximum)
    assert selected["nominal_woc_mm"] == pytest.approx(.25 * 6.35)
    assert selected["load_deviation_mm"] == pytest.approx(.1 * selected["nominal_woc_mm"])
    assert selected["nominal_woc_mm"] + selected["load_deviation_mm"] == selected["modeled_peak_woc_mm"]


def test_already_lighter_source_is_never_widened_to_the_preferred_band_ceiling():
    p = plan(policy="depth_first", source_nominal_woc_mm=1.489115283462403,
             source_peak_woc_mm=1.6380268118086436)
    assert p.peak_woc_mm.maximum == 1.6380268118086436


@pytest.mark.parametrize("ceiling", [.1, .5, 1.5])
def test_user_peak_ceiling_is_a_hard_limit_even_below_automatic_lower_band(ceiling):
    p = plan(policy="depth_first", max_woc_mm=ceiling)
    assert 0 < p.peak_woc_mm.minimum <= p.peak_woc_mm.maximum <= ceiling
    assert p.selected(p.peak_woc_mm.maximum)["modeled_peak_woc_mm"] <= ceiling


def test_lighter_fallback_can_relax_only_the_automatic_lower_band():
    p = plan(policy="depth_first")
    selected = p.selected(.1)
    assert selected["below_preferred_radial_band"]
    assert selected["nominal_woc_mm"] + selected["load_deviation_mm"] == .1


def test_zero_deviation_remains_zero():
    p = plan(policy="depth_first", source_peak_woc_mm=3.543122)
    assert p.selected(1)["load_deviation_mm"] == 0


def test_calculate_apply_readback_planning_does_not_ratchet_the_peak_or_deviation():
    p = plan(policy="depth_first")
    chosen = p.peak_woc_mm.maximum * .8
    for _ in range(20):
        selected = p.selected(chosen)
        assert selected["modeled_peak_woc_mm"] == chosen
        p = plan(policy="depth_first", source_nominal_woc_mm=selected["nominal_woc_mm"],
                 source_peak_woc_mm=selected["nominal_woc_mm"] + selected["load_deviation_mm"])
        assert p.peak_woc_mm.maximum == chosen
        assert p.source_deviation_ratio == pytest.approx(.1)


@pytest.mark.parametrize("bad", [None, True, False, "1", 0, -1, float("nan"), float("inf")])
@pytest.mark.parametrize("field", ["cutter_diameter_mm", "source_nominal_woc_mm", "source_peak_woc_mm", "max_woc_mm"])
def test_invalid_dimensions_are_not_silently_repaired(field, bad):
    with pytest.raises(ValueError, match="finite and positive"):
        plan(**{field: bad})


@pytest.mark.parametrize("policy", ["", "other", True, 3, [], {}])
def test_invalid_policy_is_refused(policy):
    with pytest.raises(ValueError, match="adaptive_radial_policy"):
        plan(policy=policy)


def test_inconsistent_peak_or_cutter_geometry_is_refused():
    with pytest.raises(ValueError, match="at least optimal load"):
        plan(source_peak_woc_mm=3)
    with pytest.raises(ValueError, match="cutter diameter"):
        plan(source_peak_woc_mm=7)


def test_preserve_cannot_shrink_source_peak_to_hide_an_explicit_user_conflict():
    with pytest.raises(ValueError, match="exceeds Max WOC"):
        plan(max_woc_mm=1)
    with pytest.raises(ValueError, match="remain unchanged"):
        plan().selected(1)


@pytest.mark.parametrize("peak", [True, "1", 0, -1, math.nan, math.inf, 2])
def test_selected_plan_cannot_exceed_its_valid_peak_envelope(peak):
    with pytest.raises(ValueError):
        plan(policy="depth_first").selected(peak)
