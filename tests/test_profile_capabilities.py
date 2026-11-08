"""Native pass roles for the profile calculator, separate from legacy tuning.

The frozen 70-strategy survey is supplemented by the two strategy types found
in the installed Fusion survey on 2026-11-07. These rows are literal native
schemas, including Model Area Clearance's surprising finishing category.
"""
import copy
import json
import math
from pathlib import Path

import pytest

from fusion_addins.MymillCuttingData.capabilities import discover, profile_controls


SURVEY = json.loads((Path(__file__).parent / "fixtures/fusion_capability_survey.json").read_text())
TOOL = {"type": "flat end mill", "unit": "millimeters", "BMC": "carbide",
        "geometry": {"DC": 6.35, "NOF": 3, "LCF": 18, "LB": 25}}
MILLING = {"isMillingStrategy": True, "isRotaryStrategy": False}
MODEL_AREA_CLEARANCE = {
    "name": "model_area_clearance", "title": "Model Area Clearance",
    "category": {
        "isMillingStrategy": True, "isTurningStrategy": False,
        "isDrillingStrategy": False, "isCuttingStrategy": False,
        "isAdditiveStrategy": False, "isFinishingStrategy": True,
        "isRotaryStrategy": False,
    },
    "parameters": [
        {"name": "tool_spindleSpeed", "value": 5000.0, "unit_type": 4,
         "enabled": True, "editable": True, "visible": True, "deprecated": False},
        {"name": "tool_feedCutting", "value": 1000.0, "unit_type": 3,
         "enabled": True, "editable": True, "visible": True, "deprecated": False},
        {"name": "stepover", "value": 0.44449999999999995, "unit_type": 1,
         "enabled": True, "editable": True, "visible": True, "deprecated": False},
        {"name": "maximumStepdown", "value": 0.1, "unit_type": 1,
         "enabled": True, "editable": True, "visible": True, "deprecated": False},
        {"name": "fineStepdown", "value": 0.010000000000000002, "unit_type": 1,
         "enabled": True, "editable": True, "visible": True, "deprecated": False},
    ],
}
HOLE_MACHINING = {
    "name": "hole_machining", "title": "Hole Machining",
    "category": {
        "isMillingStrategy": False, "isTurningStrategy": False,
        "isDrillingStrategy": False, "isCuttingStrategy": False,
        "isAdditiveStrategy": False, "isFinishingStrategy": False,
        "isRotaryStrategy": False,
    },
    "input_error": "3 : Hole Machining functionality is not currently available.",
    "parameters": [],
}


def parameter(name, value=0.2, unit_type=1, **state):
    return {"name": name, "title": "Localized native label", "value": value,
            "unit_type": unit_type, "enabled": True, "editable": True,
            "visible": True, "deprecated": False, **state}


def controls(parameters, strategy="future_milling_strategy", category=None, tool=None):
    return profile_controls(strategy, category or MILLING, parameters, tool or TOOL)


def assert_axis(axis):
    assert axis["role"] in {"command", "assumption", "helix_pitch", "none"}
    assert set(axis) >= {"role", "parameter", "enable_updates", "source_mm"}
    assert axis["parameter"] is None or isinstance(axis["parameter"], str)
    assert isinstance(axis["enable_updates"], dict)
    assert all(v in {"true", "false"} for v in axis["enable_updates"].values())
    assert axis["source_mm"] is None or math.isfinite(axis["source_mm"])
    if axis["role"] in {"assumption", "none"}:
        assert axis["parameter"] is None and axis["source_mm"] is None
        assert axis["enable_updates"] == {}
    else:
        assert axis["parameter"] is not None and axis["source_mm"] is not None
    if "available_with_radial_passes" in axis:
        assert axis["role"] == "assumption"
        assert_axis(axis["available_with_radial_passes"])


@pytest.mark.parametrize("row", SURVEY + [MODEL_AREA_CLEARANCE, HOLE_MACHINING], ids=lambda r: r["name"])
def test_all_surveyed_strategies_have_explicit_well_formed_roles_without_mutation(row):
    before = copy.deepcopy(row)
    result = discover(row["name"], row["category"], row["parameters"], TOOL)["profile_controls"]
    assert result["reason"]
    for axis in ("doc", "woc"):
        assert_axis(result[axis])
    assert row == before


def test_legacy_strategy_recognition_is_unchanged_by_profile_metadata():
    unsupported = {row["name"] for row in SURVEY
                   if not discover(row["name"], row["category"], row["parameters"], TOOL)["supported"]}
    assert unsupported == {
        "feature_construction", "folder", "hole_recognition", "inspect_surface", "manual",
        "probe", "probe_geometry", "bar_pull", "turning_stock_transfer", "subspindle_grab", "subspindle_return",
    }
    assert len(SURVEY) - len(unsupported) == 59


def test_model_area_clearance_has_cut_controls_despite_finishing_category():
    row = MODEL_AREA_CLEARANCE
    result = discover(row["name"], row["category"], row["parameters"], TOOL)
    assert result["supported"] and result["model_profile"] is None
    assert result["profile_controls"]["doc"] == {
        "role": "command", "parameter": "maximumStepdown", "enable_updates": {}, "source_mm": 1.0}
    assert result["profile_controls"]["woc"]["parameter"] == "stepover"
    assert result["profile_controls"]["woc"]["source_mm"] == pytest.approx(4.445)


def test_unavailable_hole_machining_has_an_explanation_and_no_milling_model():
    row = HOLE_MACHINING
    result = discover(row["name"], row["category"], row["parameters"], TOOL)
    assert not result["supported"] and result["model_profile"] is None
    assert "no directly editable" in result["profile_controls"]["reason"]
    assert {result["profile_controls"][axis]["role"] for axis in ("doc", "woc")} == {"none"}


def test_unknown_milling_strategy_uses_native_controls_independent_of_titles():
    result = controls([parameter("maximumStepdown", 0.3), parameter("optimalLoad", 0.05)])
    assert result["doc"] == {"role": "command", "parameter": "maximumStepdown", "enable_updates": {}, "source_mm": 3.0}
    assert result["woc"] == {"role": "command", "parameter": "optimalLoad", "enable_updates": {}, "source_mm": 0.5}


def test_rotary_stepdown_is_ordinary_depth_but_angular_stepover_is_not_width():
    parameters = [parameter("stepdown", 0.1), parameter("angularStepover", 15, unit_type=2)]
    result = controls(parameters, category={**MILLING, "isRotaryStrategy": True})
    assert result["doc"]["parameter"] == "stepdown" and result["doc"]["source_mm"] == 1.0
    assert result["woc"]["role"] == "assumption"
    assert controls(parameters)["doc"]["role"] == "assumption"


@pytest.mark.parametrize("axis,native,flag", [
    ("doc", "maximumStepdown", "doMultipleDepths"),
    ("woc", "maximumStepover", "setStepover"),
])
def test_native_mode_can_activate_an_ordinary_cut_increment(axis, native, flag):
    parameters = [parameter(native, 0.0, enabled=False, editable=False),
                  parameter(flag, False, unit_type=None)]
    result = controls(parameters)
    assert result[axis] == {"role": "command", "parameter": native,
                            "enable_updates": {flag: "true"}, "source_mm": 0.0}
    # Discovery describes the explicit plan; it never toggles the native mode.
    assert parameters[1]["value"] is False


@pytest.mark.parametrize("flag_state", [None, {"enabled": False}, {"editable": False},
                                       {"visible": False}, {"deprecated": True},
                                       {"value": "false"}, {"value": True}])
@pytest.mark.parametrize("axis,native,flag", [
    ("doc", "maximumStepdown", "doMultipleDepths"),
    ("woc", "maximumStepover", "setStepover"),
])
def test_inactive_cut_increment_requires_an_available_editable_boolean_mode(axis, native, flag, flag_state):
    parameters = [parameter(native, 0.2, enabled=False, editable=False)]
    if flag_state is not None:
        parameters.append({**parameter(flag, False, unit_type=None), **flag_state})
    assert controls(parameters)[axis]["role"] == "assumption"


def test_finishing_contour_does_not_treat_disabled_native_width_as_actual_stock():
    result = controls([
        parameter("maximumStepdown", 2.0),
        parameter("maximumStepover", 0.60325, enabled=False, editable=False),
        parameter("doRoughingPasses", False, unit_type=None),
    ], strategy="contour2d")
    assert result["woc"] == {
        "role": "assumption", "parameter": None, "enable_updates": {}, "source_mm": None,
        "available_with_radial_passes": {
            "role": "command", "parameter": "maximumStepover",
            "enable_updates": {"doRoughingPasses": "true"}, "source_mm": 6.0325,
        },
    }


def test_contour_already_using_radial_passes_has_an_editable_width_command():
    result = controls([parameter("maximumStepover", 0.025),
                       parameter("doRoughingPasses", True, unit_type=None)], strategy="contour2d")
    assert result["woc"] == {"role": "command", "parameter": "maximumStepover", "enable_updates": {}, "source_mm": 0.25}


def test_bore_pitch_and_optional_radial_passes_are_explicitly_separate():
    result = controls([
        parameter("threadPitch", 0.1, enabled=False, editable=False),
        parameter("useAngle", True, unit_type=None),
        parameter("doMultiplePasses", False, unit_type=None),
        parameter("stepover", 0.0, enabled=False, editable=False),
    ], strategy="bore")
    assert result["doc"] == {"role": "helix_pitch", "parameter": "threadPitch",
                              "enable_updates": {"useAngle": "false"}, "source_mm": 1.0}
    assert result["woc"]["role"] == "assumption"
    assert result["woc"]["available_with_radial_passes"]["enable_updates"] == {"doMultiplePasses": "true"}


@pytest.mark.parametrize("pitch", [None, parameter("threadPitch", 0.1, unit_type=2)])
def test_bore_without_length_pitch_never_relabels_ordinary_stepdown_as_helix_pitch(pitch):
    parameters = [parameter("maximumStepdown", 0.3)] + ([pitch] if pitch else [])
    assert controls(parameters, strategy="bore")["doc"]["role"] == "none"


@pytest.mark.parametrize("flag_state", [None, {"enabled": False}, {"editable": False},
                                       {"deprecated": True}, {"value": False}, {"value": "true"}])
def test_disabled_bore_pitch_requires_an_available_angle_mode_flag(flag_state):
    parameters = [parameter("threadPitch", 0.1, enabled=False, editable=False)]
    if flag_state is not None:
        parameters.append({**parameter("useAngle", True, unit_type=None), **flag_state})
    assert controls(parameters, strategy="bore")["doc"]["role"] == "none"


def test_deprecated_native_length_cannot_be_activated_by_an_available_mode_flag():
    result = controls([parameter("maximumStepdown", enabled=False, editable=False, deprecated=True),
                       parameter("doMultipleDepths", False, unit_type=None)])
    assert result["doc"]["role"] == "assumption"


def test_thread_pitch_is_feature_geometry_even_with_a_generic_depth_parameter():
    result = controls([parameter("threadPitch", 0.15), parameter("maximumStepdown", 0.3)], strategy="thread")
    assert result["doc"]["role"] == "none" and "feature geometry" in result["reason"]


@pytest.mark.parametrize("strategy,tool_type", [
    ("chamfer", "flat end mill"), ("chamfer2d", "flat end mill"), ("deburr", "flat end mill"),
    ("contour2d", "chamfer mill"), ("trace", "engrave/chamfer mill"), ("trace", "chamfer_mill"),
])
def test_chamfer_depth_is_declared_contact_height_instead_of_feature_size(strategy, tool_type):
    result = controls([parameter("maximumStepdown", 0.1), parameter("chamferWidth", 0.05),
                       parameter("chamferTipOffset", 0.01)], strategy=strategy, tool={**TOOL, "type": tool_type})
    assert result["doc"] == {"role": "assumption", "parameter": None, "enable_updates": {}, "source_mm": None}
    assert "contact height" in result["reason"]


def test_entry_pitch_fine_depth_cusp_and_feature_controls_are_not_ordinary_commands():
    parameters = [parameter(name) for name in (
        "maximumRampZStepdown", "fineStepdown", "finishingStepdown", "minimumStepdown",
        "cuspHeight", "cuspStepover", "finishingStepover", "depthOfCut", "chamferWidth",
        "threadPitch", "numberOfStepovers", "maximumStepdownJobline", "tool_stepdown")]
    result = controls(parameters)
    assert {result[axis]["role"] for axis in ("doc", "woc")} == {"assumption"}
    # The old baseline tuner remains untouched, including its historical list
    # of visible positive increments. New profile writers use explicit roles.
    capabilities = discover("future_milling_strategy", MILLING, parameters, TOOL)
    assert "maximumRampZStepdown" in {p["name"] for p in capabilities["passes"]}


@pytest.mark.parametrize("state", [{"unit_type": 2}, {"unit_type": True}, {"unit_type": "1"},
                                  {"value": True}, {"value": None}, {"value": float("nan")},
                                  {"value": float("inf")}, {"value": "0.2"},
                                  {"enabled": False}, {"editable": False},
                                  {"visible": False}, {"deprecated": True}])
def test_untyped_nonfinite_or_unavailable_lengths_do_not_become_commands(state):
    result = controls([parameter("maximumStepdown", **state), parameter("optimalLoad", **state)])
    assert {result[axis]["role"] for axis in ("doc", "woc")} == {"assumption"}


@pytest.mark.parametrize("category", [{"isDrillingStrategy": True}, {"isTurningStrategy": True},
                                      {"isCuttingStrategy": True}, {"isAdditiveStrategy": True}])
def test_other_processes_keep_their_typed_controls_and_never_get_fake_milling_depth(category):
    parameters = [parameter("maximumStepdown"), parameter("maximumStepover"),
                  parameter("tool_spindleSpeed", 2400, unit_type=4),
                  parameter("tool_feedCutting", 600, unit_type=3)]
    result = discover("other_native_process", category, parameters, TOOL)
    assert result["profile_controls"]["doc"]["role"] == "none"
    assert result["profile_controls"]["woc"]["role"] == "none"
    assert result["profile_controls"]["reason"]
    assert result["supported"] is (not category.get("isAdditiveStrategy", False))
    assert {p["name"] for p in result["feeds"]} == {"tool_feedCutting"}


def test_empty_milling_schema_still_has_declared_assumptions_and_a_reason():
    result = controls([])
    assert {result[axis]["role"] for axis in ("doc", "woc")} == {"assumption"}
    assert "declared profile assumption" in result["reason"]
