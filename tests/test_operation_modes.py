import pytest

from mymill_feeds.operation_modes import supported_modes, operation_mode_capabilities
from mymill_feeds.panel_cli import calculate_operation


def request(operation="contour2d"):
    return {
        "strategy": operation, "material": "aluminum", "machine_profile": "mymill",
        "aggressiveness": 50, "max_doc_mm": 1, "max_woc_mm": 1,
        "surface_speed_m_min": {"minimum": 70, "maximum": 80},
        "tool": {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                 "geometry": {"DC": 6.35, "NOF": 3, "LCF": 18, "LB": 25}},
    }


def test_supported_modes_wraps_native_choices_as_tuple():
    choices = operation_mode_capabilities("adaptive2d", "flat_endmill")["supported_modes"]
    assert supported_modes("adaptive2d", "flat_endmill") == tuple(choices)


def test_default_request_is_numerically_identical_to_omitted_mode():
    r = request()
    omitted = calculate_operation(r)
    r.update(calculation_mode="default", radial_chip_thinning=None)
    assert calculate_operation(r) == omitted


def test_roughing_and_finishing_select_distinct_data_with_same_bounds():
    r = request()
    r["calculation_mode"] = "roughing"
    rough = calculate_operation(r)
    r["calculation_mode"] = "finishing"
    finish = calculate_operation(r)
    assert rough["calculation_mode"]["profile"] == "standard"
    assert finish["calculation_mode"]["profile"] == "profile_finishing"
    assert rough["result"]["feed_mm_min"] > finish["result"]["feed_mm_min"]
    for recipe in (rough, finish):
        cut=recipe["result"]
        assert cut["plunge_mm_min"] / (cut["rpm"] * cut["chipload_mm"]) == pytest.approx(.4)
    for key in ("doc_mm", "woc_mm"):
        assert rough["result"]["recommendation_diagnostics"]["limits"][key]["upper"] == finish["result"]["recommendation_diagnostics"]["limits"][key]["upper"]
    assert rough["result"]["surface_speed_m_min"] <= 80
    assert finish["result"]["surface_speed_m_min"] <= 80


def test_contour_correction_raises_feed_preserving_target_chipload():
    r = request()
    r["radial_chip_thinning"] = False
    off = calculate_operation(r)
    r["radial_chip_thinning"] = True
    on = calculate_operation(r)
    assert on["result"]["feed_mm_min"] > off["result"]["feed_mm_min"]
    assert on["result"]["chipload_mm"] == pytest.approx(off["result"]["chipload_mm"], rel=1e-4)
    assert on["calculation_mode"]["radial_chip_thinning_enabled"] is True
    assert on["result"]["feed_diagnostics"]["radial_feed_multiplier"] > 1


def test_explicit_correction_needs_declared_engagement():
    r = request(); r.pop("max_woc_mm"); r["radial_chip_thinning"] = True
    with pytest.raises(ValueError, match="explicit maximum engagement"):
        calculate_operation(r)


def test_baseline_does_not_silently_ignore_mode():
    r = request(); r.update(capabilities={"mode": "baseline"}, calculation_mode="roughing")
    with pytest.raises(ValueError, match="unsupported"):
        calculate_operation(r)


def test_hsm_can_disable_correction_without_losing_intent():
    r = request("adaptive2d"); r.update(calculation_mode="hsm", radial_chip_thinning=False)
    result = calculate_operation(r)
    assert result["calculation_mode"]["profile"] == "adaptive_roughing"
    assert result["calculation_mode"]["radial_chip_thinning_enabled"] is False
    assert result["result"]["valid"]
