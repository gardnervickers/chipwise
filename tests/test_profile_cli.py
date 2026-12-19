"""Profile orchestration: assumptions, native commands and stable load inputs."""
import copy
import json
import math
import os
from pathlib import Path

import pytest

from mymill_feeds.panel_cli import calculate_operation


ROOT = Path(__file__).resolve().parents[1]


@pytest.fixture
def native_profile(monkeypatch):
    binary = ROOT / "target/release/chipwise-feeds-native"
    assert binary.is_file(), "Build the source-compatible native backend first"
    monkeypatch.setenv("FUSION_CAM_FEEDS_BACKEND", "rust")
    monkeypatch.setenv("FUSION_CAM_FEEDS_NATIVE", str(binary))
    monkeypatch.delenv("FUSION_CAM_FEEDS_NATIVE_SHA256", raising=False)


def axis(role, parameter=None, **more):
    return {"role": role, "parameter": parameter, "source_mm": None, "enable_updates": {}, **more}


def request(strategy="adaptive2d", **changes):
    result = {"strategy": strategy, "cutting_profile": "auto", "cut_load_percent": 50,
              "material": "aluminum", "machine_profile": "mymill",
              "tool": {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                       "geometry": {"DC": 6.35, "NOF": 3, "LCF": 18, "LB": 25}},
              "capabilities": {"supported": True, "mode": "baseline",
                  "category": {"isMillingStrategy": True}, "profile_controls": {
                      "doc": axis("command", "maximumStepdown"), "woc": axis("command", "optimalLoad")}}}
    result.update(changes)
    return result


def test_profile_routing_precedes_legacy_baseline(native_profile):
    result = calculate_operation(request())
    assert result["ok"], result
    assert result["profile_resolution"]["requested"] == "auto"
    assert result["profile_resolution"]["resolved"] == "roughing"
    assert result.get("mode") != "baseline"
    assert result["plan"]["variables"]["doc"]["role"] == "command"
    assert result["resolved_bounds"]["stock_inferred"] is False
    json.dumps(result, allow_nan=False)


def test_finishing_contour_width_is_an_assumption(native_profile):
    data = request("contour2d", operation_context={"roughing_passes": False})
    data["capabilities"]["profile_controls"]["woc"] = axis("assumption")
    a = calculate_operation(data)
    assert a["ok"], a
    width = a["plan"]["variables"]["woc"]
    assert width["role"] == "assumption"
    assert width["native_parameter"] is None and width["native_value_mm"] is None
    assert width["modeled_value_mm"] == pytest.approx(6.35 * .04)
    assert a["resolved_bounds"]["woc_mm"]["minimum"] == a["resolved_bounds"]["woc_mm"]["maximum"]
    # Neither model stock metadata nor the currently applied radial increment
    # changes the declared finishing cut. Those old collectors are not inputs.
    changed = copy.deepcopy(data)
    changed["operation_context"].update(contour_geometry={"radial_stock_mm": 4, "stock": "different"},
                                         facing={"raster": {"span_mm": 999}})
    changed["operation_engagement"] = {"doc_mm": .1, "woc_mm": 4}
    b = calculate_operation(changed)
    assert b["result"] == a["result"]
    assert b["resolved_bounds"] == a["resolved_bounds"]


def test_full_slot_profile_does_not_invent_radial_passes(native_profile):
    data = request("contour2d", cutting_profile="slotting", operation_context={"roughing_passes": False})
    data["capabilities"]["profile_controls"]["woc"] = axis("assumption")
    result = calculate_operation(data)
    assert result["ok"], result
    width = result["plan"]["variables"]["woc"]
    assert width["role"] == "fixed" and width["fixed_by_profile"] is True
    assert width["modeled_value_mm"] == pytest.approx(6.35)
    assert width["native_parameter"] is None


def test_adaptive_peak_translates_to_nominal_without_reference_ratchet(native_profile):
    data = request(operation_context={"nominal_load_mm": 1, "maximum_load_mm": 1.25})
    first = calculate_operation(data)
    assert first["ok"], first
    adaptive = first["adaptive_engagement"]
    assert adaptive["nominal_woc_mm"] * 1.25 == pytest.approx(first["result"]["woc_mm"])
    assert first["plan"]["variables"]["woc"]["native_value_mm"] == adaptive["nominal_woc_mm"]
    reapplied = copy.deepcopy(data)
    reapplied["operation_context"].update(nominal_load_mm=adaptive["nominal_woc_mm"], maximum_load_mm=adaptive["modeled_peak_woc_mm"])
    reapplied["operation_engagement"] = {"doc_mm": first["preset"]["doc_mm"], "woc_mm": adaptive["nominal_woc_mm"]}
    second = calculate_operation(reapplied)
    assert second["ok"], second
    assert second["load_diagnostics"] == first["load_diagnostics"]
    assert second["result"] == first["result"]
    assert second["adaptive_engagement"]["nominal_woc_mm"] == pytest.approx(adaptive["nominal_woc_mm"])


def test_programmed_cut_depth_caps_search_and_explains_levels(native_profile):
    data = request(operation_context={"cut_depth_mm": 2, "even_stepdowns": True})
    result = calculate_operation(data)
    assert result["ok"], result
    assert result["resolved_bounds"]["doc_mm"]["maximum"] == 2
    assert 0 < result["preset"]["doc_mm"] <= 2
    assert result["plan"]["depth_levels_estimate"] >= 1
    assert result["plan"]["cycle_time_predicted"] is False
    with pytest.raises(ValueError, match="minimum exceeds"):
        calculate_operation({**data, "min_doc_mm": 3})


def test_native_bore_pitch_and_programmed_contact_diameter(native_profile, monkeypatch):
    data = request("bore", cutting_profile="boring", operation_context={"hole_diameter_mm": 15,
                   "contact_diameter_mm": 14, "outgoing_radial_stock_mm": .5, "compensation_type": "computer"})
    data["capabilities"]["profile_controls"] = {"doc": axis("helix_pitch", "threadPitch"), "woc": axis("assumption")}
    # The new profile route cannot quietly choose Python circular-feed math.
    monkeypatch.delenv("FUSION_CAM_FEEDS_BACKEND")
    result = calculate_operation(data)
    assert result["ok"], result
    assert result["plan"]["variables"]["doc"]["role"] == "helix_pitch"
    assert result["plan"]["depth_levels_estimate"] is None
    assert result["feed_reference"] == "tool_center_3d"
    pitch = result["preset"]["doc_mm"]
    assert result["preset"]["cutting_feedrate_mm_min"] == pytest.approx(
        result["result"]["feed_mm_min"] * math.hypot(math.pi * (14 - 6.35), pitch) / (math.pi * 14))
    assert result["plan"]["variables"]["woc"]["native_value_mm"] is None


@pytest.mark.parametrize("value", [True, -1, 101, float("nan"), "bad"])
def test_invalid_slider_rejected_before_native(value):
    with pytest.raises(ValueError, match="Cut load"):
        calculate_operation(request(cut_load_percent=value))


def test_unsupported_native_operation_never_gets_a_model():
    data = request()
    data["capabilities"].update(supported=False, reason="No editable cutting data")
    with pytest.raises(ValueError, match="No editable cutting data"):
        calculate_operation(data)


def test_chamfer_contact_geometry_is_actionable(native_profile):
    data = request("chamfer2d", cutting_profile="chamfering", tool={"type": "chamfer mill", "BMC": "carbide",
                   "geometry": {"DC": 6, "NOF": 3, "LCF": 6, "LB": 25, "tip-diameter": 0, "TA": 45}})
    data["capabilities"]["profile_controls"] = {"doc": axis("assumption"), "woc": axis("assumption")}
    from mymill_feeds.tool_values import MissingToolValues
    with pytest.raises(MissingToolValues) as error:
        calculate_operation(data)
    rows = {row["key"]: row for row in error.value.payload["tool_values"]}
    assert rows["included_angle_deg"]["status"] == "missing"
    assert rows["tip_diameter_mm"]["value"] == 0
    data["tool_values"] = {"included_angle_deg": 90, "tip_diameter_mm": 0}
    result = calculate_operation(data)
    assert result["ok"], result
    assert result["plan"]["variables"]["doc"]["role"] == "assumption"


def test_selected_circle_kinematics_independent_of_wall_profile(native_profile):
    data = request("contour2d", operation_context={"roughing_passes": False, "compensation_type": "computer",
                   "path_feed": {"kind": "internal_circle", "validated": True,
                                 "contact_diameter_mm": 10, "geometry_fingerprint": "declared-circle-proof"}})
    data["capabilities"]["profile_controls"]["woc"] = axis("assumption")
    result = calculate_operation(data)
    assert result["ok"], result
    assert result["profile_resolution"]["resolved"] == "wall_finishing"
    assert result["feed_reference"] == "tool_center_xy"
    assert result["preset"]["cutting_feedrate_mm_min"] == pytest.approx(result["result"]["feed_mm_min"] * (10 - 6.35) / 10)
    assert result["circular_feed"]["geometry_fingerprint"] == "declared-circle-proof"
    assert result["plan"]["variables"]["woc"]["native_value_mm"] is None


def test_drill_feed_ceiling_honored_without_lowering_floor(native_profile):
    data = request("drill", cutting_profile="drilling", cut_load_percent=100, hole_depth_mm=12,
                   operation_context={"cycle_type": "drilling"},
                   tool={"type": "drill", "BMC": "hss", "geometry": {"DC": 6, "NOF": 2, "LCF": 48, "LB": 60}})
    data["capabilities"] = {}
    original = calculate_operation(data)
    assert original["ok"], original
    low = original["resolved_bounds"]["chipload_mm"]["minimum"]
    high = original["resolved_bounds"]["chipload_mm"]["maximum"]
    data["drill_feed_per_rev_mm"] = (low + high) / 2
    result = calculate_operation(data)
    assert result["ok"], result
    assert result["result"]["chipload_mm"] <= data["drill_feed_per_rev_mm"] + 1e-9
    assert result["resolved_bounds"]["chipload_mm"]["minimum"] == low
    data["drill_feed_per_rev_mm"] = low / 2
    with pytest.raises(ValueError, match="profile floor"):
        calculate_operation(data)


def test_facing_profile_uses_automatic_speed_data(native_profile):
    data = request("face", operation_context={"cut_depth_mm": 2},
                   facing_limits={"chipload_mm": {"minimum": .1, "maximum": .125}, "max_axial_doc_mm": 2,
                                  "source": "Explicit test insert envelope", "basis": "user_assumption"},
                   tool={"type": "face mill", "BMC": "carbide", "geometry": {"DC": 50, "NOF": 4, "LCF": 12, "LB": 48}})
    data["capabilities"]["profile_controls"]["woc"] = axis("command", "stepover")
    result = calculate_operation(data)
    assert result["ok"], result
    assert result["profile_resolution"]["resolved"] == "facing"
    assert result["speed_resolution"] is not None
    assert result["preset"]["spindle_speed_rpm"] > 0
    assert result["preset"]["doc_mm"] == pytest.approx(2, abs=1e-9)
    assert result["plan"]["depth_levels_estimate"] == 1
    assert result["resolved_bounds"]["chipload_mm"]["minimum"] == .1
    assert result["resolved_bounds"]["facing_limits"]["insert_load_validated"] is False


@pytest.mark.parametrize("profile", ["roughing", "wall_finishing", "floor_finishing"])
def test_bore_rejects_ordinary_milling_profile_meaning(native_profile, profile):
    data = request("bore", cutting_profile=profile, operation_context={"hole_diameter_mm": 20, "compensation_type": "computer"})
    data["capabilities"]["profile_controls"] = {"doc": axis("helix_pitch", "threadPitch"), "woc": axis("assumption")}
    with pytest.raises(ValueError, match="matching process profile"):
        calculate_operation(data)


def test_bore_3d_feed_for_small_center_circle(native_profile):
    data = request("bore", cutting_profile="boring", operation_context={"hole_diameter_mm": 6.7, "compensation_type": "computer"})
    data["capabilities"]["profile_controls"] = {"doc": axis("helix_pitch", "threadPitch"), "woc": axis("assumption")}
    result = calculate_operation(data)
    assert result["ok"], result
    h = result["helical_feed"]
    assert result["preset"]["cutting_feedrate_mm_min"] == h["tool_center_3d_feed_mm_min"]
    assert h["tool_center_3d_feed_mm_min"] > h["tool_center_xy_feed_mm_min"]
    assert h["contour_xy_feed_mm_min"] == result["result"]["feed_mm_min"]
    assert h["orbit_time_min"] * h["tool_center_3d_feed_mm_min"] == pytest.approx(
        math.hypot(math.pi * (6.7 - 6.35), result["preset"]["doc_mm"]))


def test_profile_discovery_does_not_require_the_calculator(monkeypatch):
    from mymill_feeds.profiles import list_builtin_profiles
    monkeypatch.delenv("FUSION_CAM_FEEDS_BACKEND", raising=False)
    monkeypatch.delenv("FUSION_CAM_FEEDS_NATIVE", raising=False)
    assert "aluminum" in list_builtin_profiles("materials")
    assert "mymill" in list_builtin_profiles("machines")


def test_configured_catalog_propagates_native_failure(monkeypatch):
    monkeypatch.setenv("FUSION_CAM_FEEDS_BACKEND", "rust")
    monkeypatch.delenv("FUSION_CAM_FEEDS_NATIVE", raising=False)
    from mymill_feeds.native_backend import NativeBackendError
    from mymill_feeds.cut_profiles import cut_profile_catalog
    with pytest.raises(NativeBackendError, match="not configured"):
        cut_profile_catalog()
