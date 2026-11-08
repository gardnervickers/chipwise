"""Operation recognition and profile applicability are separate contracts.

The source catalogue is the native solver's exported catalogue, so its hints
are checked directly rather than copied into another production routing table.
Fusion's 55 current strategies and the frozen 70-schema survey have 72 names
in their union; a known operation may deliberately retain source cutting data.
"""
import copy
import json
from pathlib import Path
from types import SimpleNamespace

import pytest

from fusion_addins.MymillCuttingData.capabilities import discover
from mymill_feeds import profile_cli
from mymill_feeds.native_backend import _profiles
from mymill_feeds.profiles import load_machine_profile, load_material_profile, load_strategy_profile
from mymill_feeds.recipe_cli import _tool_from_record
from mymill_feeds.tool_values import MissingToolValues


ROOT = Path(__file__).resolve().parents[1]
CATALOG = json.loads((ROOT / "crates/chipwise-feeds/src/tables/cut_profiles.json").read_text())
PROFILES = {profile["id"]: profile for profile in CATALOG["profiles"]}
FROZEN = json.loads((Path(__file__).parent / "fixtures/fusion_capability_survey.json").read_text())
CURRENT_STRATEGIES = {
    "adaptive", "adaptive2d", "blend", "bore", "chamfer", "chamfer2d", "circular", "contour2d",
    "pocket2d", "drill", "engrave", "face", "feature_construction", "flat", "flow", "flow2",
    "folder", "hole_recognition", "inclined_walls", "inspect_surface", "profile2d", "hole_machining",
    "manual", "model_area_clearance", "rotary_contour", "rotary_pocket", "deburr", "geodesic",
    "multiaxis_finishing", "multiaxis_roughing", "advanced_swarf", "three_plus_two", "morph",
    "morphed_spiral", "multi_axis_contour", "multi_axis_morph", "contour3d", "pocket_clearing",
    "horizontal", "parallel", "pencil", "radial", "scallop", "spiral", "probe", "probe_geometry",
    "project", "ramp", "corner", "rotary_finishing", "slot", "steep_and_shallow", "swarf", "thread", "trace",
}
ROUGHING = {"adaptive", "adaptive2d", "pocket2d", "pocket_clearing", "model_area_clearance",
            "rotary_pocket", "multiaxis_roughing", "three_plus_two"}
SURFACE_FINISHING = {"parallel", "scallop", "flow", "flow2", "morph", "spiral", "radial", "pencil",
                     "project", "ramp", "steep_and_shallow", "blend", "geodesic", "morphed_spiral",
                     "contour3d", "rotary_finishing"}
NONCUT = {"feature_construction", "folder", "hole_recognition", "inspect_surface", "manual",
          "probe", "probe_geometry", "bar_pull", "turning_stock_transfer", "subspindle_grab", "subspindle_return"}
SPECIALTY_SOURCE = {"engrave", "inclined_walls", "profile2d", "rotary_contour", "multiaxis_finishing",
                    "advanced_swarf", "multi_axis_contour", "multi_axis_morph", "corner", "swarf"}
TURNING = {row["name"] for row in FROZEN if row["category"].get("isTurningStrategy")}
TOOL = {"type": "flat end mill", "unit": "millimeters", "BMC": "carbide",
        "geometry": {"DC": 6.35, "NOF": 3, "LCF": 18, "stickout_mm": 25}}


def applicable_hints(operation, family):
    """Inspect the declarative rule/family intersection, without solving a cut."""
    return {rule["profile"] for rule in CATALOG["suggestion_rules"]
            if operation in rule["operations"]
            and family in PROFILES[rule["profile"]]["families"]}


@pytest.mark.parametrize("operations,family,expected", [
    (ROUGHING, "flat_endmill", "roughing"),
    (SURFACE_FINISHING, "ball_endmill", "surface_finishing"),
    ({"contour", "contour2d", "trace"}, "flat_endmill", "wall_finishing"),
    ({"flat", "horizontal"}, "flat_endmill", "floor_finishing"),
    ({"slot"}, "flat_endmill", "slotting"),
    ({"face"}, "face_mill", "facing"),
    ({"bore", "circular"}, "flat_endmill", "boring"),
    ({"chamfer", "chamfer2d", "deburr"}, "chamfer_mill", "chamfering"),
    ({"drill"}, "drill", "drilling"),
    ({"drill"}, "spot_drill", "drilling"),
    ({"drill"}, "tap", "tapping"),
    ({"drill"}, "reamer", "reaming"),
    ({"thread"}, "thread_mill", "thread_milling"),
])
def test_surveyed_cutting_operations_have_a_compatible_explicit_hint(operations, family, expected):
    for operation in operations:
        assert applicable_hints(operation, family) == {expected}, operation


def test_every_current_and_frozen_strategy_has_an_explicit_coverage_decision():
    frozen = {row["name"] for row in FROZEN}
    assert len(CURRENT_STRATEGIES) == 55 and len(frozen) == 70
    union = CURRENT_STRATEGIES | frozen
    assert len(union) == 72
    model_suggestions = (ROUGHING | SURFACE_FINISHING | {"contour2d", "trace", "flat", "horizontal",
                         "slot", "face", "bore", "circular", "chamfer", "chamfer2d", "deburr", "drill", "thread"})
    assert union == model_suggestions | NONCUT | SPECIALTY_SOURCE | TURNING | {"hole_machining"}
    # Source data is a documented capability scope, not an unrecognized name.
    assert PROFILES["source_data"]["families"] == ["*"]
    assert PROFILES["source_data"]["model"] == {"kind": "source_data", "load_metric": None}
    assert PROFILES["source_data"]["description"] and PROFILES["source_data"]["assumptions"]


@pytest.mark.parametrize("operation", sorted(NONCUT | SPECIALTY_SOURCE | TURNING | {"hole_machining", "future_milling_2040"}))
def test_operations_without_an_applicable_model_do_not_gain_a_family_default_hint(operation):
    assert applicable_hints(operation, "flat_endmill") == set()
    assert applicable_hints(operation, "ball_endmill") == set()


def test_family_filters_do_not_treat_every_tool_as_an_endmill():
    for family in ("face_mill", "ball_endmill", "chamfer_mill", "drill", "spot_drill", "tap", "reamer", "thread_mill", "unsupported"):
        assert applicable_hints("adaptive2d", family) == set()
    for family in ("flat_endmill", "single_flute_endmill", "bullnose_endmill"):
        assert applicable_hints("contour2d", family) == {"wall_finishing"}
        assert family in PROFILES["slotting"]["families"]  # User can declare a heavy/full-width contour.
    for family in ("turning general", "laser cutter", "probe", "tapered mill", "unknown future tool"):
        assert family not in CATALOG["family_defaults"]


def test_legacy_load_model_absence_does_not_make_a_recognized_surface_operation_unknown():
    row = next(row for row in FROZEN if row["name"] == "parallel")
    capabilities = discover(row["name"], row["category"], row["parameters"], TOOL)
    assert capabilities["supported"] and capabilities["model_profile"] is None
    assert capabilities["feeds"] and capabilities["profile_controls"]["woc"]["role"] == "command"
    assert applicable_hints(row["name"], "ball_endmill") == {"surface_finishing"}


@pytest.mark.parametrize("tool_type,family", [
    ("flat end mill", "flat_endmill"), ("bull nose end mill", "bullnose_endmill"),
    ("ball end mill", "ball_endmill"), ("chamfer mill", "chamfer_mill"),
    ("engrave/chamfer mill", "chamfer_mill"), ("face mill", "face_mill"),
    ("drill", "drill"), ("spot drill", "spot_drill"),
    ("tap right hand", "tap"), ("tap left hand", "tap"),
    ("thread mill", "thread_mill"), ("reamer", "reamer"),
])
def test_profile_family_import_uses_canonical_types_instead_of_legacy_palette_subset(tool_type, family):
    record = {**TOOL, "type": tool_type}
    assert profile_cli._family(record) == family


@pytest.mark.parametrize("geometry,family", [({"NOF": 1}, "single_flute_endmill"), ({"RE": 0.5}, "bullnose_endmill")])
def test_flat_cutter_flute_count_and_corner_radius_refine_profile_family(geometry, family):
    assert profile_cli._family({**TOOL, "geometry": {**TOOL["geometry"], **geometry}}) == family


@pytest.mark.parametrize("values,geometry", [
    ({"flutes": 1}, {}), ({"flutes": 3}, {"NOF": 1}), ({"corner_radius_mm": 0}, {"RE": 0.5}),
])
def test_profile_family_and_imported_snapshot_agree_when_explicit_values_override_fusion_geometry(values, geometry):
    record = {**TOOL, **values, "geometry": {**TOOL["geometry"], **geometry}}
    imported, _ = _tool_from_record(record, index=0, default_tool_material="carbide")
    assert profile_cli._family(record) == imported.family


@pytest.mark.parametrize("tool_type", ["turning general", "laser cutter", "tapered mill", "probe", "future cutter"])
def test_known_specialty_and_unknown_tool_types_have_an_honest_source_family(tool_type):
    assert profile_cli._family({**TOOL, "type": tool_type}) == "unsupported"


@pytest.mark.parametrize("tool_type,family,geometry,extra", [
    ("ball end mill", "ball_endmill", "ball", {}),
    ("chamfer mill", "chamfer_mill", "chamfer", {"included_angle_deg": 90, "tip-diameter": 0}),
])
def test_native_snapshot_carries_the_effective_diameter_family_and_explicit_cutter_geometry(tool_type, family, geometry, extra):
    record = {**TOOL, "type": tool_type, "geometry": {**TOOL["geometry"], **extra}}
    tool, _ = _tool_from_record(record, index=0, default_tool_material="carbide")
    snapshot = _profiles({"machine": load_machine_profile("pm728vt"), "tool": tool,
                          "material": load_material_profile("aluminum"), "strategy": load_strategy_profile("profile_finishing")})
    assert snapshot["tool"]["family"] == family and snapshot["family"]["geometry"] == geometry
    if family == "ball_endmill":
        assert snapshot["tool"]["ballnose"] is True and snapshot["family"]["ballnose"] is True
    else:
        assert snapshot["tool"]["tip_diameter_mm"] == 0
        assert snapshot["tool"]["included_angle_deg"] == 90
        assert snapshot["tool"]["geometry_sources"]["included_angle_deg"]["basis"] == "explicit"


def test_ambiguous_chamfer_angle_is_not_promoted_to_explicit_geometry():
    record = {**TOOL, "type": "chamfer mill", "description": "90 degree engraving cutter",
              "geometry": {**TOOL["geometry"], "TA": 45, "SIG": 90, "tip-diameter": 0}}
    tool, _ = _tool_from_record(record, index=0, default_tool_material="carbide")
    assert tool.included_angle_deg is None
    assert "included_angle_deg" not in tool.geometry_sources


@pytest.mark.parametrize("requested", ["auto", "roughing"])
@pytest.mark.parametrize("reason", ["Unsupported native orientation", None, ""])
def test_explicit_source_scope_cannot_be_overridden_into_a_milling_load_model(monkeypatch, requested, reason):
    calls = []

    def resolve(operation, family, requested):
        calls.append((operation, family, requested))
        resolved = "roughing" if requested == "auto" else requested
        return {"requested": requested, "resolved": resolved, "suggested": "roughing",
                "source": "operation_context", "profile": copy.deepcopy(PROFILES[resolved])}

    def source(data, resolution, percent):
        return {"ok": True, "warnings": [], "profile_resolution": resolution,
                "load_diagnostics": {"status": "not_modeled"}}

    monkeypatch.setattr(profile_cli, "resolve_cut_profile", resolve)
    monkeypatch.setattr(profile_cli, "_source_data", source)
    monkeypatch.setattr(profile_cli, "calculate_profiled", lambda *args, **kwargs: pytest.fail("source scope entered a milling solve"))
    scope = {"mode": "source_data"}
    if reason is not None:
        scope["reason"] = reason
    request = {"strategy": "adaptive2d", "tool": TOOL, "cutting_profile": requested,
               "capabilities": {"profile_scope": scope}}
    if requested == "auto":
        result = profile_cli.calculate_profile_operation(request)
        assert result["profile_resolution"]["resolved"] == "source_data"
        assert result["warnings"]
        if reason:
            assert reason in result["warnings"]
        assert result["load_diagnostics"]["status"] == "not_modeled"
        assert [call[2] for call in calls] == ["auto", "source_data"]
    else:
        with pytest.raises(ValueError, match="Source data"):
            profile_cli.calculate_profile_operation(request)
        assert [call[2] for call in calls] == ["roughing"]


def test_snapshot_without_editable_cutting_data_is_rejected_before_profile_resolution(monkeypatch):
    monkeypatch.setattr(profile_cli, "resolve_cut_profile", lambda *args: pytest.fail("noncut operation acquired profile resolution"))
    request = {"strategy": "folder", "tool": TOOL, "cutting_profile": "roughing",
               "capabilities": {"supported": False, "reason": "No editable cutting-data controls"}}
    with pytest.raises(ValueError, match="No editable cutting-data controls"):
        profile_cli.calculate_profile_operation(request)


def test_explicit_nonmilling_category_cannot_acquire_milling_model_when_scope_metadata_is_missing(monkeypatch):
    monkeypatch.setattr(profile_cli, "resolve_cut_profile", lambda *args: {
        "resolved": "roughing", "profile": copy.deepcopy(PROFILES["roughing"])})
    request = {"strategy": "turning_profile", "tool": TOOL, "cutting_profile": "roughing",
               "capabilities": {"supported": True, "category": {"isTurningStrategy": True}}}
    with pytest.raises(ValueError, match="native process.*Source data"):
        profile_cli.calculate_profile_operation(request)


def test_chamfer_with_ambiguous_angle_requests_explicit_contact_geometry_before_solving(monkeypatch):
    monkeypatch.setattr(profile_cli, "resolve_cut_profile", lambda *args: {
        "resolved": "chamfering", "profile": copy.deepcopy(PROFILES["chamfering"])})
    monkeypatch.setattr(profile_cli, "calculate_profiled", lambda *args, **kwargs: pytest.fail("missing chamfer geometry reached solve"))
    request = {"strategy": "chamfer2d", "tool": {**TOOL, "type": "chamfer mill",
               "geometry": {**TOOL["geometry"], "TA": 45}}}
    with pytest.raises(MissingToolValues) as error:
        profile_cli.calculate_profile_operation(request)
    missing = {row["key"] for row in error.value.payload["tool_values"] if row["status"] == "missing"}
    assert missing == {"included_angle_deg", "tip_diameter_mm"}


@pytest.mark.parametrize("tool_type,profile,extra", [
    ("ball end mill", "surface_finishing", {}),
    ("chamfer mill", "chamfering", {"included_angle_deg": 90, "tip_diameter_mm": 0}),
])
def test_effective_diameter_models_keep_uncommanded_contact_depth_as_explicit_fixed_input(monkeypatch, tool_type, profile, extra):
    captured = {}

    def solve(*args, **kwargs):
        captured.update(kwargs)
        return SimpleNamespace(result=None, error="Captured request", best_attempt=None,
                               resolved_bounds={}, load_diagnostics={}, warnings=[])

    monkeypatch.setattr(profile_cli, "resolve_cut_profile", lambda *args: {
        "resolved": profile, "profile": copy.deepcopy(PROFILES[profile])})
    monkeypatch.setattr(profile_cli, "calculate_profiled", solve)
    request = {"strategy": "flow2" if tool_type == "ball end mill" else "chamfer2d",
               "tool": {**TOOL, "type": tool_type}, "tool_values": extra,
               "material": "aluminum", "machine_profile": "pm728vt", "fixed_doc_mm": 0.3,
               "capabilities": {"profile_controls": {
                   "doc": {"role": "assumption", "parameter": None, "enable_updates": {}, "source_mm": None},
                   "woc": {"role": "assumption", "parameter": None, "enable_updates": {}, "source_mm": None}}}}
    result = profile_cli.calculate_profile_operation(request)
    assert result["error"] == "Captured request"
    assert captured["optimize_doc"] is False and captured["fixed_doc_mm"] == 0.3
