"""Entry geometry, units and control provenance at the Fusion boundary."""
import pytest
from fusion_addins.MymillCuttingData.entry_context import ramp_context


def control(name, value, unit_type=None, enabled=True):
    return {"name": name, "value": value, "unit_type": unit_type, "enabled": enabled}


def helix():
    return [control("doRamp", True), control("rampType", "helix"),
            control("rampAngle", 2, 2), control("minimumRampDiameter", .3175, 1),
            control("helicalRampDiameter", .60325, 1),
            control("rampTaperAngle", 1, 2), control("maximumRampZStepdown", .1, 1),
            control("tool_feedRamp", 175, 3)]


@pytest.mark.parametrize("strategy", ["adaptive", "adaptive2d"])
def test_native_adaptive_lengths_convert_to_mm_but_angle_and_feed_do_not(strategy):
    ramp = ramp_context(strategy, helix())
    assert ramp["enabled"] is True and ramp["type"] == "helix"
    assert ramp["min_center_diameter_mm"] == pytest.approx(3.175)
    assert ramp["max_center_diameter_mm"] == pytest.approx(6.0325)
    assert ramp["max_stepdown_mm"] == pytest.approx(1)
    assert ramp["angle_deg"] == 2 and ramp["taper_angle_deg"] == 1
    assert ramp["source_feed_mm_min"] == 175
    assert ramp["feed_reference"] == "tool_center_3d"


def test_preset_ramp_type_does_not_invent_face_mill_entry_geometry():
    schema = [control("tool_rampType", "helix", enabled=False),
              control("tool_rampAngle", 2, 2), control("tool_feedRamp", 200, 3)]
    ramp = ramp_context("face", schema)
    assert ramp["type"] is None and ramp["angle_deg"] is None
    assert ramp["enabled"] is None and ramp["feed_reference"] is None
    assert ramp["source_feed_mm_min"] == 200


def test_disabled_contour_entry_controls_do_not_supply_zero_geometry():
    schema = [control("doRamp", False), control("rampType", "", enabled=False),
              control("rampAngle", 2, 2, enabled=False),
              control("minimumRampDiameter", 0, 1, enabled=False),
              control("helicalRampDiameter", 0, 1, enabled=False),
              control("tool_feedRamp", 175, 3, enabled=False)]
    ramp = ramp_context("contour2d", schema)
    assert ramp["enabled"] is False
    assert ramp["angle_deg"] is None and ramp["min_center_diameter_mm"] is None
    assert ramp["max_center_diameter_mm"] is None
    assert ramp["source_feed_mm_min"] == 175


@pytest.mark.parametrize("value", [float("nan"), float("inf"), True, "2"])
def test_invalid_scalar_is_unknown_and_remains_json_serializable(value):
    import json
    ramp = ramp_context("adaptive", [control("rampAngle", value, 2)])
    assert ramp["angle_deg"] is None
    json.dumps(ramp, allow_nan=False)


def test_unexpected_unit_type_does_not_silently_treat_angle_as_length():
    ramp = ramp_context("adaptive", [control("minimumRampDiameter", 2, 2)])
    assert ramp["min_center_diameter_mm"] is None


def test_other_milling_entries_keep_source_feed_without_claiming_verified_convention():
    ramp = ramp_context("pocket2d", helix())
    assert ramp["source_feed_mm_min"] == 175
    assert ramp["feed_reference"] is None


def test_unit_conversion_overflow_is_unknown():
    ramp = ramp_context("adaptive", [control("minimumRampDiameter", 1e308, 1)])
    assert ramp["min_center_diameter_mm"] is None
