"""Real native examples for the explicit cutting-profile policy.

These are model acceptance cases using frozen fixtures, not physical machining
recipes. Wide numeric bounds, unit identities and relationships are intentional:
an optimizer improvement should not require blessing one part's old recipe.
Fusion regeneration, pass counts and Apply isolation require native fixtures.
"""
from __future__ import annotations

from dataclasses import asdict, dataclass, field, replace
import json
import math
from pathlib import Path

import pytest

from mymill_feeds.cut_profiles import calculate_profiled, resolve_cut_profile
from mymill_feeds.models import Range
from mymill_feeds.native_backend import NativeBackendError, native
from mymill_feeds.path_feed import helical_circular_feed as reference_helical_circular_feed
from mymill_feeds.panel_cli import calculate_operation
from mymill_feeds.profiles import (
    load_machine_profile,
    load_material_profile,
    load_strategy_profile,
    resolve_tool_by_id,
)
from mymill_feeds.recipe_cli import _tool_from_record


ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target/release/chipwise-feeds-native"
STANDARD_TOOL = "speed_tiger_1_4_3fl"
DECLARED_FACING_LIMITS = {
    "chipload_mm": {"minimum": 0.04, "maximum": 0.10},
    "max_axial_doc_mm": 2.0,
    "source": "Example operator-declared insert limits; not manufacturer verified",
    "basis": "user_assumption",
}

# Exercise the existing native protocol endpoint even though the application
# compatibility facade does not currently expose this audit helper.
helical_circular_feed = native(reference_helical_circular_feed)


@dataclass(frozen=True)
class ExampleCut:
    id: str
    profile: str = "roughing"
    operation: str = "adaptive"
    tool_id: str = STANDARD_TOOL
    material: str = "aluminum"
    options: dict = field(default_factory=dict)


# Keep the setup explicit. A Fusion strategy suggests a profile, but never
# supplies a measured radial engagement for a finishing contour.
CUTS = [
    ExampleCut("adaptive-al-short"),
    ExampleCut("adaptive-al-light", "wall_finishing", options={"fixed_woc_mm": 0.10}),
    ExampleCut("adaptive-al-chill", options={"cut_load_percent": 0}),
    ExampleCut("adaptive-long-reach"),
    ExampleCut("adaptive-steel", material="steel_1018"),
    ExampleCut("adaptive-single-flute", tool_id="speed_tiger_5_16_1fl"),
    ExampleCut("micro-al", tool_id="spetool_1_32_carbide"),
    ExampleCut("small-hss-steel", tool_id="hss_1_8_precision_mathews", material="steel_1018"),
    ExampleCut("large-bullnose", tool_id="kodiak_3_8_3fl_bullnose"),
    ExampleCut("wall-finish-025", "wall_finishing", "contour2d", options={"fixed_woc_mm": 0.25}),
    ExampleCut("wall-finish-010", "wall_finishing", "contour2d", options={"fixed_woc_mm": 0.10}),
    ExampleCut("contour-heavy", "roughing", "contour2d"),
    ExampleCut("contour-full-slot", "slotting", "contour2d"),
    ExampleCut("slot-al", "slotting", "slot2d"),
    ExampleCut("slot-steel", "slotting", "slot2d", material="steel_1018"),
    ExampleCut("locked-slot-chill", "slotting", "slot2d"),
    ExampleCut("face-50-declared", "facing", "face", "face_mill_50mm_apkt1604"),
    ExampleCut("face-low-limit", "facing", "face", "face_mill_50mm_apkt1604"),
    ExampleCut("face-one-level", "facing", "face", "face_mill_50mm_apkt1604"),
    ExampleCut("face-missing-data", "facing", "face", "face_mill_50mm_apkt1604"),
    ExampleCut("floor-flat", "floor_finishing", "horizontal"),
    ExampleCut("ball-surface", "surface_finishing", "parallel", "kodiak_3_16_ball"),
    ExampleCut("ball-above-equator", "surface_finishing", "scallop", "kodiak_3_16_ball"),
    ExampleCut("chamfer-edge", "chamfering", "chamfer2d", "engraver_90deg_6mm"),
    ExampleCut("chamfer-chill", "chamfering", "chamfer2d", "engraver_90deg_6mm"),
    ExampleCut("bore-large", "boring", "bore"),
    ExampleCut("bore-near-cutter", "boring", "bore"),
    ExampleCut("bore-pilot-clearance", "boring", "bore"),
    ExampleCut("drill-al-6", "drilling", "drill", "chicago_latrobe_57723_6mm_drill"),
    ExampleCut("drill-steel-6", "drilling", "drill", "chicago_latrobe_57723_6mm_drill", "a36_hot_rolled"),
    ExampleCut("drill-large-torque", "drilling", "drill", "chicago_latrobe_57723_6mm_drill", "stainless_steel"),
    ExampleCut("drill-deep", "drilling", "drill", "chicago_latrobe_57723_6mm_drill"),
    ExampleCut("spot", "drilling", "drill", "hss_5mm_spot_drill", "a36_hot_rolled"),
    ExampleCut("tapping", "tapping", "drill"),
    ExampleCut("thread-mill", "thread_milling", "thread"),
    ExampleCut("brass-profile", material="brass"),
    ExampleCut("cap-and-min", "wall_finishing", "contour2d"),
    ExampleCut("inches-equivalent"),
    ExampleCut("missing-native"),
]


@pytest.fixture(autouse=True)
def native_examples(monkeypatch):
    assert BINARY.is_file(), (
        "Build the source-compatible backend with nix develop -c cargo build "
        "--locked --release -p chipwise-feeds --bin chipwise-feeds-native"
    )
    monkeypatch.setenv("FUSION_CAM_FEEDS_BACKEND", "rust")
    monkeypatch.setenv("FUSION_CAM_FEEDS_NATIVE", str(BINARY))
    monkeypatch.delenv("FUSION_CAM_FEEDS_NATIVE_SHA256", raising=False)


def solve(case, *, tool=None, **options):
    tool = tool or resolve_tool_by_id(case.tool_id)
    resolution = resolve_cut_profile(case.operation, tool.family, case.profile)
    strategy = load_strategy_profile(resolution["profile"]["strategy_profile"])
    return calculate_profiled(
        load_machine_profile("mymill"), tool,
        load_material_profile(case.material), strategy,
        operation=case.operation, cutting_profile=case.profile,
        **({"seed": 7, "restarts": 16} | case.options | options),
    )


def assert_valid_cut(out, *, profile, load=50):
    assert out.error is None, out.error
    result = out.result
    assert result is not None and result.valid, out.best_attempt
    assert not result.violations
    request, bounds, diagnostics = out.request, out.resolved_bounds, out.load_diagnostics
    tool, machine = request.tool, request.machine
    assert out.profile_resolution["resolved"] == profile
    assert out.profile_resolution["stock_inferred"] is False
    assert bounds["stock_inferred"] is False
    assert bounds["engagement_basis"] == "selected_profile_and_explicit_inputs"
    assert diagnostics["status"] == "applied"
    assert diagnostics["cut_load_percent"] == load
    assert diagnostics["metric"] == "modeled_average_tangential_cutting_force_n"
    assert diagnostics["peak_force_is_budgeted"] is False
    assert diagnostics["workholding_capacity_verified"] is False
    assert diagnostics["cutting_data_floors_preserved"]
    assert diagnostics["hard_limits_preserved"]
    assert result.cutting_force_n <= diagnostics["force_budget_n"] * (1 + 1e-7)
    assert diagnostics["selected_force_n"] == pytest.approx(result.cutting_force_n)
    assert diagnostics["force_budget_n"] == pytest.approx(
        diagnostics["reference_force_n"] * diagnostics["budget_fraction"]
    )

    assert 0 < machine.min_rpm - 1e-6 <= result.rpm <= machine.max_rpm + 1e-6
    assert 0 < result.feed_mm_min <= machine.max_feed_mm_min + 1e-6
    assert 0 < result.doc_mm <= min(tool.stickout_mm, tool.flute_length_mm or tool.stickout_mm) + 1e-6
    assert 0 < result.woc_mm <= tool.diameter_mm + 1e-6
    for name in ("doc_mm", "woc_mm", "surface_speed_m_min", "chipload_mm"):
        value = getattr(result, name)
        assert bounds[name]["minimum"] - 1e-7 <= value <= bounds[name]["maximum"] + 1e-7
    assert result.surface_speed_m_min == pytest.approx(
        math.pi * result.effective_diameter_mm * result.rpm / 1000
    )
    drill = tool.family in {"drill", "spot_drill"}
    assert result.feed_mm_min == pytest.approx(
        result.adjusted_chipload_mm * result.rpm * (1 if drill else tool.flutes)
    )
    assert result.feed_diagnostics.feed_per_revolution_mm == pytest.approx(result.feed_mm_min / result.rpm)
    if drill:
        area = math.pi * (tool.diameter_mm**2 - (request.constraints.pilot_diameter_mm or 0)**2) / 4
        assert result.mrr_cm3_min == pytest.approx(area * result.feed_mm_min / 1000)
    else:
        assert result.mrr_cm3_min == pytest.approx(result.doc_mm * result.woc_mm * result.feed_mm_min / 1000)
    if bounds["deflection_policy"] == "limit":
        assert result.deflection_mm <= bounds["max_deflection_mm"] * (1 + 1e-6)
    # This checks every nested number too, including reports for an infeasible
    # alternate; NaN/Infinity must never escape through the public result.
    json.dumps(asdict(out), allow_nan=False)
    return result


def assert_budget_infeasible(out):
    assert out.result is None
    assert out.error and "load budget" in out.error
    assert out.load_diagnostics["status"] == "budget_infeasible"
    assert out.load_diagnostics["cutting_data_floors_preserved"]
    assert out.load_diagnostics["hard_limits_preserved"]
    assert out.request.constraints.max_cutting_force_n == out.load_diagnostics["force_budget_n"]
    json.dumps(asdict(out), allow_nan=False)


def assert_slider_policy(case, *, tool=None, infeasible_loads=(), **options):
    outcomes = [solve(case, tool=tool, cut_load_percent=load, **options) for load in (0, 50, 100)]
    references = [out.load_diagnostics["reference_force_n"] for out in outcomes]
    assert all(reference is not None and reference > 0 for reference in references)
    assert references == pytest.approx([references[0]] * 3)
    assert [out.load_diagnostics["budget_fraction"] for out in outcomes] == pytest.approx([0.35, 0.75, 1])
    for load, out in zip((0, 50, 100), outcomes):
        if load in infeasible_loads:
            assert_budget_infeasible(out)
        else:
            assert_valid_cut(out, profile=case.profile, load=load)
        assert out.resolved_bounds == outcomes[-1].resolved_bounds
    # An unchanged input must not ratchet down the full-envelope reference.
    again = solve(case, tool=tool, cut_load_percent=0, **options)
    assert again.load_diagnostics == outcomes[0].load_diagnostics
    assert again.result == outcomes[0].result
    return outcomes


def assert_face_case(case):
    options = {"facing_limits": DECLARED_FACING_LIMITS, "surface_speed": Range.fixed(100)}
    if case.id == "face-missing-data":
        with pytest.raises(ValueError, match="(?i)facing limits.*chipload.*axial.*provenance"):
            solve(case, surface_speed=Range.fixed(100))
        return
    if case.id == "face-low-limit":
        options["facing_limits"] = DECLARED_FACING_LIMITS | {"max_axial_doc_mm": 0.5}
        options["max_doc_mm"] = 2.0
    elif case.id == "face-one-level":
        options |= {"fixed_doc_mm": 2.0, "cut_load_percent": 100}
    out = solve(case, **options)
    result = assert_valid_cut(out, profile="facing", load=options.get("cut_load_percent", 50))
    assert result.doc_mm <= options["facing_limits"]["max_axial_doc_mm"] + 1e-7
    resolved = out.resolved_bounds["facing_limits"]
    assert resolved["basis"] == "user_assumption"
    assert resolved["source"] == DECLARED_FACING_LIMITS["source"]
    assert not resolved["insert_load_validated"]
    assert out.resolved_bounds["chipload_mm"] == {"minimum": 0.04, "maximum": 0.10}
    if case.id == "face-one-level":
        assert result.doc_mm == 2.0
        assert math.ceil(2.0 / result.doc_mm) == 1
    elif case.id == "face-low-limit":
        assert math.ceil(2.0 / result.doc_mm) >= 4


def assert_profile_helix(output, *, contour_diameter, cutter_diameter, pitch):
    """Check motion from geometry and orbit time, independently of conversion code."""
    assert output["feed_reference"] == "tool_center_3d"
    assert output["model_feed_reference"] == "contour_xy"
    model_feed = output["result"]["feed_mm_min"]
    center_diameter = contour_diameter - cutter_diameter
    assert center_diameter > 0 and pitch > 0
    orbit_time = math.pi * contour_diameter / model_feed
    center_xy_length = math.pi * center_diameter
    center_3d_length = math.hypot(center_xy_length, pitch)
    expected_xy = center_xy_length / orbit_time
    expected_axial = pitch / orbit_time
    expected_3d = center_3d_length / orbit_time
    helix = output["helical_feed"]
    assert helix["input_reference"] == "contour_xy"
    assert helix["contour_diameter_mm"] == contour_diameter
    assert helix["tool_center_diameter_mm"] == pytest.approx(center_diameter)
    assert helix["axial_pitch_mm_per_orbit"] == pitch
    assert helix["orbit_time_min"] == pytest.approx(orbit_time)
    assert helix["contour_xy_feed_mm_min"] == pytest.approx(model_feed)
    assert helix["tool_center_xy_feed_mm_min"] == pytest.approx(expected_xy)
    assert helix["axial_feed_mm_min"] == pytest.approx(expected_axial)
    assert helix["tool_center_3d_feed_mm_min"] == pytest.approx(expected_3d)
    assert math.hypot(expected_xy, expected_axial) == pytest.approx(expected_3d)
    preset = output["preset"]
    assert preset["cutting_feedrate_mm_min"] == pytest.approx(expected_3d)
    assert preset["cutting_feedrate_mm_min"] * orbit_time == pytest.approx(center_3d_length)
    assert preset["lead_in_feedrate_mm_min"] == pytest.approx(expected_3d * 0.6)
    assert preset["lead_out_feedrate_mm_min"] == pytest.approx(expected_3d * 0.6)
    assert preset["cutting_feedrate_mm_min"] > expected_xy
    assert helix["within_feed_limit"]
    assert preset["cutting_feedrate_mm_min"] <= output["machine"]["max_feed_mm_min"]
    # The legacy specialized result retains its planar projection. A second
    # diameter or pitch correction must not be applied to that projection.
    if "tool_center_feed_mm_min" in output["result"]:
        assert output["result"]["tool_center_feed_mm_min"] == pytest.approx(expected_xy)


def assert_bore_case(case):
    tool = resolve_tool_by_id(case.tool_id)
    data = {"strategy": "bore", "material": "aluminum", "machine_profile": "mymill",
            "machine_limits": {}, "cutting_profile": "boring", "cut_load_percent": 50,
            "tool": {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                     "geometry": {"DC": tool.diameter_mm, "NOF": tool.flutes,
                                  "LCF": tool.flute_length_mm, "stickout_mm": tool.stickout_mm,
                                  "helix_angle_deg": tool.helix_angle_deg}},
            "operation_context": {"contact_diameter_mm": tool.diameter_mm}}
    if case.id == "bore-pilot-clearance":
        with pytest.raises(ValueError, match="(?i)(diameter|internal|cutter)"):
            helical_circular_feed(
                feed_mm_min=100, input_reference="contour_xy",
                contour_diameter_mm=tool.diameter_mm, cutter_diameter_mm=tool.diameter_mm,
                side="internal", axial_pitch_mm_per_orbit=0.2, max_feed_mm_min=6000,
            )
        with pytest.raises(ValueError, match="(?i)(diameter|internal|cutter)"):
            calculate_operation(data)
        return
    # The explicit diameter establishes kinematics; the profile supplies the
    # modeled cut envelope. Neither one claims to reconstruct remaining stock.
    hole = 20.0 if case.id == "bore-large" else tool.diameter_mm + 0.3
    out = solve(case)
    result = assert_valid_cut(out, profile="boring")
    assert result.woc_mm == tool.diameter_mm
    converted = helical_circular_feed(
        feed_mm_min=result.feed_mm_min, input_reference="contour_xy",
        contour_diameter_mm=hole, cutter_diameter_mm=tool.diameter_mm,
        side="internal", axial_pitch_mm_per_orbit=result.doc_mm,
        max_feed_mm_min=out.request.machine.max_feed_mm_min,
    )
    ratio = (hole - tool.diameter_mm) / hole
    assert converted.tool_center_xy_feed_mm_min == pytest.approx(result.feed_mm_min * ratio)
    assert converted.axial_feed_mm_min == pytest.approx(
        converted.tool_center_xy_feed_mm_min * result.doc_mm / (math.pi * (hole - tool.diameter_mm))
    )
    assert math.hypot(converted.tool_center_xy_feed_mm_min, converted.axial_feed_mm_min) == pytest.approx(
        converted.tool_center_3d_feed_mm_min
    )
    assert converted.within_feed_limit
    data["operation_context"]["contact_diameter_mm"] = hole
    public = calculate_operation(data)
    assert public["ok"], public.get("error")
    assert_profile_helix(public, contour_diameter=hole, cutter_diameter=tool.diameter_mm,
                         pitch=public["result"]["doc_mm"])
    assert public["plan"]["variables"]["doc"]["role"] == "helix_pitch"
    assert public["plan"]["variables"]["woc"]["role"] == "fixed"
    assert public["plan"]["variables"]["woc"]["native_parameter"] is None


def assert_specialized_hole(case):
    data = {"strategy": case.operation, "material": "aluminum", "machine_profile": "mymill",
            "machine_limits": {}, "cutting_profile": case.profile, "cut_load_percent": 50}
    if case.id == "tapping":
        data |= {"tool": {"type": "tap right hand", "BMC": "hss", "unit": "millimeters",
                          "geometry": {"DC": 6, "NOF": 3, "TP": 1, "LCF": 12, "LB": 40}},
                 "operation_context": {"cycle_type": "tapping", "pitch_mm": 1}}
    else:
        data |= {"tool": {"type": "thread mill", "BMC": "carbide", "unit": "millimeters",
                          "geometry": {"DC": 3, "NOF": 3, "LCF": 6, "LB": 15}},
                 "operation_context": {"major_diameter_mm": 10, "pitch_mm": 1,
                                       "thread_length_mm": 6, "internal": True},
                 "pilot_diameter_mm": 9.0}
    before = json.dumps(data, sort_keys=True)
    output = calculate_operation(data)
    assert output["result"]["valid"]
    assert output["profile_resolution"]["resolved"] == case.profile
    assert output["profile_resolution"]["stock_inferred"] is False
    assert output["preset"]["spindle_speed_rpm"] > 0
    assert output["result"]["feed_mm_min"] > 0
    assert output["preset"]["cutting_feedrate_mm_min"] <= load_machine_profile("mymill").max_feed_mm_min
    assert json.dumps(data, sort_keys=True) == before
    json.dumps(output, allow_nan=False)
    if case.id == "tapping":
        taps = []
        for load in (0, 50, 100):
            current = calculate_operation(data | {"cut_load_percent": load})
            assert current["result"]["feed_mm_min"] == pytest.approx(current["result"]["rpm"])
            assert current["load_diagnostics"]["force_budget_n"] is None
            assert current["load_diagnostics"]["torque_reduced_by_speed"] is False
            assert current["plan"]["variables"]["doc"]["role"] == "none"
            assert current["plan"]["variables"]["woc"]["role"] == "none"
            taps.append(current)
        assert [tap["result"]["torque_nm"] for tap in taps] == pytest.approx([taps[0]["result"]["torque_nm"]] * 3)
    else:
        assert_profile_helix(output, contour_diameter=10, cutter_diameter=3, pitch=1)
        assert output["profile_resolution"]["cutter_family"] == "thread_mill"
        assert output["preset"]["doc_mm"] == 1  # Pitch remains geometry, not an optimized stepdown.
        assert 1 <= output["result"]["radial_passes"] <= 16
        assert output["result"]["cutting_force_n"] <= output["load_diagnostics"]["force_budget_n"] * (1 + 1e-7)


@pytest.mark.parametrize("case", CUTS, ids=lambda case: case.id)
def test_profile_cut_example(case, monkeypatch, tmp_path):
    if case.id == "missing-native":
        tool = resolve_tool_by_id(case.tool_id)
        monkeypatch.setenv("FUSION_CAM_FEEDS_NATIVE", str(tmp_path / "missing-native"))
        with pytest.raises(NativeBackendError, match="Could not run Rust"):
            calculate_profiled(load_machine_profile("mymill"), tool,
                               load_material_profile(case.material), load_strategy_profile("adaptive_roughing"),
                               operation=case.operation, cutting_profile=case.profile)
        with pytest.raises(NativeBackendError, match="Could not run Rust"):
            resolve_cut_profile(case.operation, tool.family, case.profile)
        return
    if case.id.startswith("face-"):
        assert_face_case(case)
        return
    if case.id.startswith("bore-"):
        assert_bore_case(case)
        return
    if case.id in {"tapping", "thread-mill"}:
        assert_specialized_hole(case)
        return
    if case.id == "locked-slot-chill":
        locked = {"fixed_doc_mm": 0.25, "fixed_woc_mm": 6.35,
                  "chipload": Range.fixed(0.025), "surface_speed": Range.fixed(60)}
        heavy = solve(case, cut_load_percent=100, **locked)
        assert_valid_cut(heavy, profile="slotting", load=100)
        chill = solve(case, cut_load_percent=0, **locked)
        assert_budget_infeasible(chill)
        assert chill.resolved_bounds == heavy.resolved_bounds
        assert chill.request.constraints.chipload_mm == Range.fixed(0.025)
        return
    if case.id == "adaptive-al-chill":
        assert_slider_policy(case)
        return
    if case.id == "inches-equivalent":
        geometry = {"DC": 6.35, "NOF": 3, "LCF": 19.05, "LB": 20, "helix_angle_deg": 45}
        metric = {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters", "geometry": geometry}
        inches = metric | {"unit": "inches", "geometry": {
            key: value if key in {"NOF", "helix_angle_deg"} else value / 25.4 for key, value in geometry.items()
        }}
        metric_tool, _ = _tool_from_record(metric, index=0, default_tool_material="carbide")
        inch_tool, _ = _tool_from_record(inches, index=0, default_tool_material="carbide")
        assert metric_tool.helix_angle_deg == inch_tool.helix_angle_deg == 45
        first, second = solve(case, tool=metric_tool), solve(case, tool=inch_tool)
        assert_valid_cut(first, profile=case.profile)
        assert_valid_cut(second, profile=case.profile)
        for key in ("rpm", "feed_mm_min", "doc_mm", "woc_mm", "surface_speed_m_min", "cutting_force_n"):
            assert getattr(first.result, key) == pytest.approx(getattr(second.result, key), rel=1e-6)
        return
    if case.id == "cap-and-min":
        tool = resolve_tool_by_id(case.tool_id)
        out = solve(case, max_doc_mm=100, min_doc_mm=1, fixed_woc_mm=0.1)
        assert_valid_cut(out, profile=case.profile)
        cap = min(tool.stickout_mm, tool.flute_length_mm)
        assert out.resolved_bounds["doc_mm"]["maximum"] == cap
        assert out.resolved_bounds["doc_mm"]["minimum"] == 1
        with pytest.raises(ValueError, match="minimum exceeds.*maximum"):
            solve(case, min_doc_mm=cap + 0.01, max_doc_mm=100)
        return

    tool = resolve_tool_by_id(case.tool_id)
    options = {}
    if case.id == "adaptive-long-reach":
        tool = replace(tool, stickout_mm=40)
    elif case.id == "large-bullnose":
        tool = replace(tool, corner_radius_mm=0.254)
    elif case.id == "ball-above-equator":
        options = {"fixed_doc_mm": tool.diameter_mm * 0.6, "fixed_woc_mm": 0.1, "cut_load_percent": 100}
    elif case.id.startswith("chamfer-"):
        tool = replace(tool, included_angle_deg=90, tip_diameter_mm=0.5)
        options = {"fixed_doc_mm": 0.2, "fixed_woc_mm": 0.1}
        if case.id == "chamfer-chill":
            # Fixed feature geometry plus the cutting-data floor can make a
            # force reduction impossible; silently shrinking an edge break is
            # not a valid way to satisfy the load slider.
            assert_slider_policy(case, tool=tool, infeasible_loads={0}, **options)
            return
    elif case.profile == "drilling":
        options["fixed_doc_mm"] = 12
        if case.id == "drill-deep":
            options["fixed_doc_mm"] = 42
        elif case.id == "drill-large-torque":
            tool = replace(tool, diameter_mm=16, stickout_mm=140, flute_length_mm=120,
                           material_overrides={})
            with pytest.raises(ValueError, match="minimum is 300 rpm.*carbide drill"):
                solve(case, tool=tool, fixed_doc_mm=32)
            # Explicitly overriding that speed conflict does not remove the
            # separate spindle-load check.
            out = solve(case, tool=tool, fixed_doc_mm=32, surface_speed=Range.fixed(20))
            assert out.result is None
            assert out.error and any(word in out.error.lower() for word in ("rpm", "torque", "speed"))
            assert out.load_diagnostics["status"] == "reference_infeasible"
            return
        elif case.id in {"drill-steel-6", "spot"}:
            # These frozen catalog entries declare one exact speed/feed.
            # Their same-envelope reference therefore cannot be reduced to
            # Normal's 75% force without violating that declared data.
            normal = solve(case, tool=tool, **options)
            assert_budget_infeasible(normal)
            assert normal.request.constraints.chipload_mm.is_fixed
            options["cut_load_percent"] = 100
    out = solve(case, tool=tool, **options)
    if case.id == "small-hss-steel":
        assert out.result is None
        assert out.error and "deflection_max" in out.error
        assert out.load_diagnostics["status"] == "reference_infeasible"
        assert out.best_attempt is not None
        assert "deflection_max" in out.best_attempt.violations
        assert out.defaults["chipload"].material_name == "steel_1018"
        assert out.defaults["chipload"].tool_material == "hss"
        # Verify the diagnosis against fixed low-chipload cuts, rather than
        # accepting any stochastic search failure as proof of infeasibility.
        bounds = out.resolved_bounds
        for width in bounds["woc_mm"].values():
            corner = solve(case, tool=tool, cut_load_percent=100,
                           fixed_doc_mm=bounds["doc_mm"]["minimum"], fixed_woc_mm=width,
                           chipload=Range.fixed(bounds["chipload_mm"]["minimum"]),
                           surface_speed=Range.fixed(bounds["surface_speed_m_min"]["minimum"]))
            assert corner.result is None
            assert corner.best_attempt is not None
            assert corner.best_attempt.deflection_mm > bounds["max_deflection_mm"]
            assert "deflection_max" in corner.best_attempt.violations
        return
    result = assert_valid_cut(out, profile=case.profile, load=options.get("cut_load_percent", case.options.get("cut_load_percent", 50)))
    if case.profile == "slotting":
        assert result.woc_mm == tool.diameter_mm
        assert out.resolved_bounds["woc_role"] == "profile_fixed"
    if case.id in {"wall-finish-025", "wall-finish-010", "adaptive-al-light"}:
        assert result.woc_mm == case.options["fixed_woc_mm"]
        assert out.resolved_bounds["woc_role"] == "user_fixed"
    if case.id in {"adaptive-al-short", "wall-finish-025", "wall-finish-010"}:
        # These declared examples can use almost the full allowed depth. The
        # preference must not collapse to many shallow levels merely to widen
        # a cut or raise feed. This is a broad behavior check, not an exact feed.
        assert result.doc_mm >= out.resolved_bounds["doc_mm"]["maximum"] * 0.9
    if case.id == "contour-heavy":
        assert out.profile_resolution["suggested"] == "wall_finishing"
        assert out.profile_resolution["resolved"] == "roughing"
        assert out.resolved_bounds["woc_mm"]["maximum"] == pytest.approx(tool.diameter_mm * 0.25)
    if case.id == "micro-al":
        assert result.doc_mm < 3
        assert result.woc_mm < 0.2
    if case.id in {"ball-surface", "ball-above-equator"}:
        radius = tool.diameter_mm / 2
        expected = tool.diameter_mm if result.doc_mm >= radius else 2 * math.sqrt(2 * radius * result.doc_mm - result.doc_mm**2)
        assert result.effective_diameter_mm == pytest.approx(expected)
        if case.id == "ball-surface":
            assert result.effective_diameter_mm < tool.diameter_mm
    if case.id == "chamfer-edge":
        assert result.effective_diameter_mm == pytest.approx(0.5 + 2 * 0.2 * math.tan(math.radians(45)))
        assert result.effective_diameter_mm < tool.diameter_mm
    if case.id == "drill-deep":
        assert any("Hole depth 7.0xD" in warning for warning in out.warnings)
        shallow = solve(case, tool=tool, fixed_doc_mm=12)
        assert out.resolved_bounds["chipload_mm"]["maximum"] < shallow.resolved_bounds["chipload_mm"]["maximum"]
    if case.id == "spot":
        assert out.profile_resolution["cutter_family"] == "spot_drill"
        assert out.resolved_bounds["woc_role"] == "profile_fixed"
    if case.id == "brass-profile":
        assert out.defaults["surface_speed"].material_name == "brass"
        assert out.defaults["chipload"].exact_override is None
        finish = solve(replace(case, profile="wall_finishing", operation="contour2d"), fixed_woc_mm=0.25)
        assert_valid_cut(finish, profile="wall_finishing")


def test_examples_cover_the_agreed_matrix_without_duplicate_ids():
    assert len(CUTS) == len({case.id for case in CUTS}) == 39


def test_auto_facing_selects_exact_depth_boundary_without_locked_speed_or_depth():
    case = next(case for case in CUTS if case.id == "face-50-declared")
    outcomes = assert_slider_policy(case, facing_limits=DECLARED_FACING_LIMITS, max_doc_mm=2)
    for out in outcomes:
        assert out.resolved_bounds["doc_role"] == "optimized"
        assert not out.request.constraints.doc_mm.is_fixed
        assert not out.request.constraints.surface_speed_m_min.is_fixed
        assert out.result.doc_mm == out.resolved_bounds["doc_mm"]["maximum"] == 2
        assert out.resolved_bounds["speed_resolution"]["source"] == "generic_facing"
        assert out.defaults["surface_speed"].input_source != "explicit"
        assert math.ceil(2 / out.result.doc_mm) == 1


def test_planar_finishing_circle_keeps_xy_feed_without_helix_pitch():
    data = {"strategy": "contour2d", "material": "aluminum", "machine_profile": "mymill",
            "machine_limits": {}, "cutting_profile": "wall_finishing", "cut_load_percent": 50,
            "fixed_woc_mm": 0.10,
            "tool": {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                     "geometry": {"DC": 6.35, "NOF": 3, "LCF": 19.05, "stickout_mm": 20,
                                  "helix_angle_deg": 45}},
            "operation_context": {"cut_depth_mm": 4, "path_feed": {
                "kind": "internal_circle", "validated": True, "contact_diameter_mm": 20,
                "geometry_fingerprint": "explicit-planar-test-circle"}}}
    output = calculate_operation(data)
    assert output["ok"], output.get("error")
    assert output["feed_reference"] == "tool_center_xy"
    assert output["model_feed_reference"] == "contour_xy"
    assert "helical_feed" not in output
    assert output["preset"]["cutting_feedrate_mm_min"] == pytest.approx(
        output["result"]["feed_mm_min"] * (20 - 6.35) / 20
    )


def test_unknown_strategy_and_incompatible_family_do_not_invent_a_stock_model():
    unknown = resolve_cut_profile("future_finishing_2040", "flat_endmill")
    assert unknown["resolved"] == "source_data"
    assert unknown["stock_inferred"] is False
    explicit = resolve_cut_profile("future_finishing_2040", "flat_endmill", "wall_finishing")
    assert explicit["resolved"] == "wall_finishing"
    assert explicit["source"] == "user"
    with pytest.raises(ValueError, match="does not support cutter family"):
        resolve_cut_profile("parallel", "ball_endmill", "slotting")


def test_same_explicit_profile_is_independent_of_source_strategy():
    # No stock or inferred residual allowance enters either request.
    contour = ExampleCut("contour", "roughing", "contour2d")
    adaptive = ExampleCut("adaptive", "roughing", "adaptive")
    first, second = solve(contour), solve(adaptive)
    assert_valid_cut(first, profile="roughing")
    assert_valid_cut(second, profile="roughing")
    assert asdict(first.result) == asdict(second.result)
    assert first.resolved_bounds == second.resolved_bounds
    assert first.load_diagnostics == second.load_diagnostics


def reaming_request():
    return {"strategy": "drill", "material": "aluminum", "machine_profile": "mymill",
            "machine_limits": {}, "cutting_profile": "reaming", "cut_load_percent": 50,
            "tool": {"type": "reamer", "BMC": "hss", "unit": "millimeters",
                     "geometry": {"DC": 6, "NOF": 6, "LCF": 20, "LB": 40}},
            "pilot_diameter_mm": 5.8, "hole_depth_mm": 12,
            "operation_context": {"cycle_type": "reaming"}}


def test_reaming_uses_a_declared_annulus_and_process_speed_control():
    data = reaming_request()
    outcomes = [calculate_operation(data | {"cut_load_percent": load}) for load in (0, 50, 100)]
    torque = [out["result"]["torque_nm"] for out in outcomes]
    assert torque == pytest.approx([torque[0]] * 3)
    rpms = [out["result"]["rpm"] for out in outcomes]
    assert rpms == sorted(rpms)
    for out in outcomes:
        assert out["result"]["valid"]
        assert out["result"]["feed_mm_min"] == pytest.approx(
            out["result"]["rpm"] * out["result"]["feed_per_rev_mm"]
        )
        assert out["resolved_bounds"]["process_geometry"]["stock_per_side_mm"] == pytest.approx(0.1)
        assert out["resolved_bounds"]["stock_inferred"] is False
        assert out["load_diagnostics"]["metric"] == "process_specific_reaming_speed"
        assert out["load_diagnostics"]["force_budget_n"] is None
        assert out["load_diagnostics"]["torque_reduced_by_speed"] is False
        assert out["plan"]["variables"]["doc"]["role"] == "none"
        assert out["plan"]["variables"]["woc"]["role"] == "none"
        json.dumps(out, allow_nan=False)


@pytest.mark.parametrize("pilot", [None, 6.0])
def test_reaming_missing_or_incompatible_pilot_is_actionable(pilot):
    data = reaming_request()
    if pilot is None:
        del data["pilot_diameter_mm"]
    else:
        data["pilot_diameter_mm"] = pilot
    with pytest.raises(ValueError, match="(?i)reaming pilot"):
        calculate_operation(data)


def test_source_data_preserves_current_cutting_data_at_every_load_setting():
    from fusion_addins.MymillCuttingData.capabilities import discover

    rows = json.loads((ROOT / "tests/fixtures/fusion_capability_survey.json").read_text())
    row = next(row for row in rows if row["name"] == "parallel")
    record = {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
              "geometry": {"DC": 6.35, "NOF": 3, "LCF": 18, "LB": 25}}
    capabilities = discover("future_finishing_2040", row["category"], row["parameters"], record)
    data = {"strategy": "future_finishing_2040", "capabilities": capabilities,
            "tool": record, "machine_profile": "mymill", "machine_limits": {},
            "cutting_profile": "auto", "cut_load_percent": 0}
    chill = calculate_operation(data)
    heavy = calculate_operation(data | {"cut_load_percent": 100})
    assert chill["profile_resolution"]["resolved"] == "source_data"
    assert chill["load_diagnostics"]["status"] == "not_modeled"
    assert chill["load_diagnostics"]["metric"] is None
    assert chill["preset"] == heavy["preset"]
    assert chill["plan"]["objective"] == "preserve_source_data"
