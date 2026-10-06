import pytest

from mymill_feeds.operation_modes import resolve_operation_mode, supported_modes, operation_mode_capabilities
from mymill_feeds.panel_cli import calculate_operation


def request(operation="contour2d"):
    return {
        "strategy": operation, "material": "aluminum", "machine_profile": "mymill",
        "aggressiveness": 50, "max_doc_mm": 1, "max_woc_mm": 1,
        "surface_speed_m_min": {"minimum": 70, "maximum": 80},
        "tool": {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                 "geometry": {"DC": 6.35, "NOF": 3, "LCF": 18, "LB": 25}},
    }


@pytest.mark.parametrize("family", ["flat_endmill", "single_flute_endmill", "bullnose_endmill"])
def test_choices_are_operation_specific(family):
    assert supported_modes("adaptive2d", family) == ("default", "roughing", "hsm")
    assert supported_modes("contour2d", family) == ("default", "roughing", "finishing")


@pytest.mark.parametrize("operation", ["face", "bore", "drill", "unknown"])
@pytest.mark.parametrize("mode", ["roughing", "finishing", "hsm"])
def test_unsupported_operation_intents_fail(operation, mode):
    with pytest.raises(ValueError, match="unsupported"):
        resolve_operation_mode(operation, "flat_endmill", "standard", calculation_mode=mode)


@pytest.mark.parametrize("family", ["face_mill", "ball_endmill", "chamfer_mill", "drill"])
def test_unsupported_geometry_has_no_intent_choices(family):
    assert supported_modes("adaptive2d", family) == ("default",)
    with pytest.raises(ValueError, match="unsupported"):
        resolve_operation_mode("adaptive2d", family, "standard", calculation_mode="hsm")


@pytest.mark.parametrize("value", [None, True, 1, "HSM", "chip_thinning", ""])
def test_bad_modes_rejected(value):
    with pytest.raises(ValueError, match="calculation_mode"):
        resolve_operation_mode("adaptive2d", "flat_endmill", "adaptive_roughing", calculation_mode=value)


@pytest.mark.parametrize("value", [0, 1, "true", "false"])
def test_correction_requires_real_boolean(value):
    with pytest.raises(ValueError, match="boolean"):
        resolve_operation_mode("contour2d", "flat_endmill", "profile_finishing", radial_chip_thinning=value)


def test_correction_is_independent_of_hsm_intent():
    mode = resolve_operation_mode("adaptive2d", "flat_endmill", "adaptive_roughing",
                                  calculation_mode="hsm", radial_chip_thinning=False)
    assert mode.profile == "adaptive_roughing"
    assert mode.radial_chip_thinning is False
    assert mode.radial_policy == "disabled_cam_or_user_owned"
    assert mode.objective == "maximize_mrr"
    assert not mode.finish_quality_validated
    assert not mode.transient_engagement_validated


@pytest.mark.parametrize("operation", ["face", "bore", "drill"])
@pytest.mark.parametrize("flag", [True, False])
def test_explicit_correction_unsupported_for_other_operations(operation, flag):
    with pytest.raises(ValueError, match="only"):
        resolve_operation_mode(operation, "flat_endmill", "standard", radial_chip_thinning=flag)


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


def test_precalculation_capabilities_use_only_native_strategy_names():
    assert operation_mode_capabilities("contour2d", "flat_endmill") == {
        "supported_modes": ["default", "roughing", "finishing"],
        "radial_chip_thinning_supported": True,
        "radial_chip_thinning_choices": [None, False, True],
    }
    for operation in ("face", "bore", "drill", "adaptive_roughing", "roughing"):
        assert operation_mode_capabilities(operation, "flat_endmill") == {
            "supported_modes": ["default"], "radial_chip_thinning_supported": False,
            "radial_chip_thinning_choices": [None],
        }


@pytest.mark.parametrize("family", ["flat_endmill", "bullnose_endmill"])
def test_3d_adaptive_has_the_same_modes_as_2d(family):
    assert supported_modes("adaptive", family) == supported_modes("adaptive2d", family)
