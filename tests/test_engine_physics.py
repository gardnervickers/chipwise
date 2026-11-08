"""Load, deflection, geometry and hole-making model checks against hand calculations."""
import math
from dataclasses import replace

import pytest

from mymill_feeds.calculator import calculate, resolve_defaults
from mymill_feeds.engine import (
    FLUTED_CORE_DIAMETER_RATIO, _engaged_geometry, _peak_ratio_cached, _tip_deflection_mm, evaluate_cut,
)
from mymill_feeds.holemaking import (
    calculate_reaming, calculate_tapping, calculate_thread_milling, circular_engagement_deg, deep_hole_derating,
)
from mymill_feeds.models import CutConstraints, Range, RecommendationRequest, SpindleRange, ToolProfile
from mymill_feeds.profiles import (
    load_machine_profile, load_material_profile, load_strategy_profile, _build_machine_profile,
)

ENDMILL = ToolProfile(name="e", tool_material="carbide", diameter_mm=6.35, flutes=3, stickout_mm=25,
                      flute_length_mm=19)
DRILL = ToolProfile(name="d", tool_material="carbide", diameter_mm=6.35, flutes=2, stickout_mm=60,
                    flute_length_mm=50, family="drill")


def request(tool=ENDMILL, machine="pm728vt", material="aluminum", **constraints):
    base = dict(doc_mm=Range.fixed(3), woc_mm=Range.fixed(1), surface_speed_m_min=Range.fixed(60),
                chipload_mm=Range.fixed(.03))
    base.update(constraints)
    return RecommendationRequest(machine=load_machine_profile(machine), tool=tool,
                                 material=load_material_profile(material), constraints=CutConstraints(**base))


def cut(req, **point):
    values = {name: getattr(req.constraints, name).minimum
              for name in ("surface_speed_m_min", "chipload_mm", "woc_mm", "doc_mm")}
    values.update(point)
    return evaluate_cut(req, **values)


def test_corner_radius_and_chamfer_engaged_geometry():
    bull = replace(ENDMILL, corner_radius_mm=1.0, family="bullnose_endmill")
    diameter, axial = _engaged_geometry(bull, "bullnose", 0.5)
    local = math.sqrt(1 - .5**2)
    assert diameter == pytest.approx(6.35 - 2 + 2 * local)
    assert axial == pytest.approx(local)
    assert _engaged_geometry(bull, "bullnose", 2.0) == (6.35, 1.0)
    chamfer = replace(ENDMILL, family="chamfer_mill", included_angle_deg=90, tip_diameter_mm=0.5)
    diameter, axial = _engaged_geometry(chamfer, "chamfer", 1.0)
    assert diameter == pytest.approx(2.5)
    assert axial == pytest.approx(math.cos(math.radians(45)))
    # The edge sits at half the included angle from the axis and the feed is
    # sideways, so a steep tool thins the chip less than a flat one.
    steep = replace(chamfer, included_angle_deg=60)
    assert _engaged_geometry(steep, "chamfer", 1.0)[1] == pytest.approx(math.sqrt(3) / 2)
    assert _engaged_geometry(steep, "chamfer", 1.0)[0] == pytest.approx(0.5 + 2 * math.tan(math.radians(30)))
    flat = replace(chamfer, included_angle_deg=120)
    assert _engaged_geometry(flat, "chamfer", 1.0)[1] == pytest.approx(0.5)
    # Ball nose keeps the legacy hemisphere formula.
    ball = replace(ENDMILL, ballnose=True)
    diameter, _ = _engaged_geometry(ball, "ball", 1.0)
    assert diameter == pytest.approx(2 * math.sqrt(1.0 * (6.35 - 1.0)))


def test_peak_force_ratio_matches_slotting_and_smooths_with_helix():
    # Straight 3-flute slot: peak sum of sin over 1.5 teeth vs mean 3/pi.
    assert _peak_ratio_cached(3, 180, 0) == pytest.approx(math.pi / 3, rel=0.02)
    light, helical = _peak_ratio_cached(3, 36, 0), _peak_ratio_cached(3, 36, 124)
    assert light > 5
    assert 1 < helical < light / 3


def test_stepped_cantilever_deflection():
    force = 100.0
    expected_full_flute = force * 25**3 / (3 * 517000 * math.pi * (FLUTED_CORE_DIAMETER_RATIO * 6.35) ** 4 / 64)
    solid = force * 25**3 / (3 * 517000 * math.pi * 6.35**4 / 64)
    tool = replace(ENDMILL, modulus_gpa=517.0)
    assert _tip_deflection_mm(replace(tool, flute_length_mm=25), force) == pytest.approx(expected_full_flute)
    stepped = _tip_deflection_mm(tool, force)
    assert solid < stepped < expected_full_flute


def test_thin_chips_raise_specific_energy_with_a_floor():
    req = request()
    thick = cut(req, woc_mm=6.35, chipload_mm=.2)
    thin = cut(req, woc_mm=.2, chipload_mm=.02)
    assert thin.specific_cutting_energy_kw_per_cm3_min > thick.specific_cutting_energy_kw_per_cm3_min
    ceiling = 0.015017 * (1 - .01 * (30 - 14)) * 1.25 * (0.1 / 0.02) ** 0.25
    assert thin.specific_cutting_energy_kw_per_cm3_min <= ceiling + 1e-12


def test_thin_chip_warning_when_radial_thinning_is_off():
    req = request(woc_mm=Range.fixed(.3), chipload_mm=Range.fixed(.03))
    assert any("rub" in w for w in cut(req).warnings)
    enabled = replace(req, constraints=replace(req.constraints, radial_chip_thinning=True))
    assert not cut(enabled).warnings


def test_slow_spindle_carbide_aluminum_is_speed_limited_not_rejected():
    outcome = calculate(load_machine_profile("pm728vt"), ENDMILL, load_material_profile("aluminum"),
                        load_strategy_profile("profile_finishing"), doc_mm=Range.fixed(6), woc_mm=Range.fixed(.3))
    assert outcome.result is not None
    assert outcome.result.rpm == pytest.approx(4000)
    assert any("limits cutting speed" in w for w in outcome.warnings)


def test_drill_defaults_use_feed_per_rev_and_drilling_speed_table():
    machine, material = load_machine_profile("pm728vt"), load_material_profile("aluminum")
    defaults = resolve_defaults(machine, DRILL, material, load_strategy_profile("standard"))
    assert defaults["chipload"].label == "Feed per Revolution"
    # RedLine's general-purpose carbide drill feed at 1/4 in: 0.003 in per lip, two lips.
    assert defaults["chipload"].base_range.minimum == pytest.approx(0.003 * 25.4 * 2)
    assert defaults["chipload"].input_source == "drill_feed_table"
    outcome = calculate(machine, DRILL, material, load_strategy_profile("standard"),
                        doc_mm=Range.fixed(10), woc_mm=Range.fixed(6.35))
    assert outcome.request.constraints.surface_speed_m_min.maximum <= 121.92
    assert outcome.result.thrust_force_n > 0


def test_deep_hole_table_and_calculation():
    assert deep_hole_derating(5, 2).surface_speed_scale == 1.0
    assert (deep_hole_derating(8, 2).surface_speed_scale, deep_hole_derating(8, 2).feed_scale) == (.8, .9)
    assert deep_hole_derating(20, 2).beyond_table
    machine, material = load_machine_profile("pm728vt"), load_material_profile("aluminum")
    strategy = load_strategy_profile("standard")
    shallow = calculate(machine, DRILL, material, strategy, doc_mm=Range.fixed(10), woc_mm=Range.fixed(6.35))
    deep = calculate(machine, DRILL, material, strategy, doc_mm=Range.fixed(32), woc_mm=Range.fixed(6.35))
    assert deep.request.constraints.chipload_mm.maximum == pytest.approx(
        shallow.request.constraints.chipload_mm.maximum * .8)
    assert any("5.0xD" in w for w in deep.warnings)
    # Explicit inputs are the caller's data and are never derated.
    explicit = calculate(machine, DRILL, material, strategy, doc_mm=Range.fixed(32), woc_mm=Range.fixed(6.35),
                         chipload=Range(.05, .1), surface_speed=Range(40, 60))
    assert explicit.request.constraints.chipload_mm == Range(.05, .1)


def test_spindle_ranges_choose_best_torque_and_flag_gaps():
    machine = _build_machine_profile({
        "name": "ranges", "max_feed_mm_min": 3000, "spindle_power_kw": 1.0,
        "speed_ranges": [{"name": "low", "min_rpm": 100, "max_rpm": 1000, "peak_torque_rpm": 300},
                         {"name": "high", "min_rpm": 1500, "max_rpm": 4000, "peak_torque_rpm": 1500}],
    })
    assert (machine.min_rpm, machine.max_rpm) == (100, 4000)
    req = replace(request(), machine=machine)
    low = cut(req, surface_speed_m_min=math.pi * 6.35 * 300 / 1000)
    assert low.spindle_range == "low"
    assert low.available_torque_nm == pytest.approx(1.0 * 9549.296585513721 / 300)
    gap = cut(req, surface_speed_m_min=math.pi * 6.35 * 1200 / 1000)
    assert "rpm_range_gap" in gap.violations


def test_cusp_and_tool_life_constraints():
    req = request(max_cusp_height_mm=1e-6)
    result = cut(req)
    assert "cusp_max" in result.violations
    fz = result.feed_diagnostics.feed_per_tooth_mm
    assert result.surface_diagnostics["feed_mark_height_mm"] == pytest.approx(fz**2 / (4 * 6.35))
    life = request(surface_speed_m_min=Range(40, 80), min_relative_tool_life=.5)
    fast = cut(life, surface_speed_m_min=80)
    assert fast.surface_diagnostics["relative_tool_life"] == pytest.approx(.5**4)
    assert "tool_life_min" in fast.violations
    outcome = calculate(load_machine_profile("pm728vt"), ENDMILL, load_material_profile("aluminum"),
                        load_strategy_profile("adaptive_roughing"), doc_mm=Range.fixed(4), woc_mm=Range.fixed(.6),
                        surface_speed=Range(40, 80), min_relative_tool_life=.5)
    assert outcome.result.surface_speed_m_min == pytest.approx(40 / .5**.25, rel=1e-3)


def test_strategy_deflection_scale_applies_to_tool_limit_only():
    machine, material = load_machine_profile("pm728vt"), load_material_profile("aluminum")
    rough = replace(load_strategy_profile("adaptive_roughing"), deflection_scale=2.0)
    outcome = calculate(machine, ENDMILL, material, rough, doc_mm=Range.fixed(3), woc_mm=Range.fixed(.6))
    assert outcome.request.constraints.max_deflection_mm == pytest.approx(ENDMILL.max_deflection_mm * 2)
    explicit = calculate(machine, ENDMILL, material, rough, doc_mm=Range.fixed(3), woc_mm=Range.fixed(.6),
                         max_deflection_mm=.01)
    assert explicit.request.constraints.max_deflection_mm == .01


def test_tapping_feed_is_pitch_times_rpm_and_torque_matches_empirical_form():
    material = load_material_profile("aluminum")
    tap = calculate_tapping(load_machine_profile("pm728vt"), material, nominal_diameter_mm=6, pitch_mm=1)
    assert tap.feed_mm_min == pytest.approx(tap.rpm)
    assert tap.surface_speed_m_min == pytest.approx(27.43)
    chip = 1 / (3 * 3) * .5  # pitch / (chamfer threads x flutes) x sin 30
    kc = material.unit_power_kw_per_cm3_min * 60000 * (0.1 / chip) ** .25 * 1.25
    assert tap.torque_nm == pytest.approx(1**2 * 6 * kc / 8000, rel=.1)


def test_reaming_follows_two_thirds_speed_and_two_to_three_times_feed():
    result = calculate_reaming(load_machine_profile("mymill"), load_material_profile("aluminum"),
                               reamer_diameter_mm=6, pilot_diameter_mm=5.7)
    ratio = load_material_profile("aluminum").tooling["hss"].chipload_ratio
    assert result.feed_per_rev_range_mm == Range(ratio.minimum * 6 * 2 * 2, ratio.maximum * 6 * 2 * 3)
    assert result.stock_per_side_mm == pytest.approx(.15)
    assert result.valid


def test_circular_engagement_internal_exceeds_straight_and_external_is_less():
    straight = math.degrees(math.acos(1 - .5 / 2))
    internal = circular_engagement_deg(cut_radius_mm=5, wall_radius_mm=4.5, cutter_diameter_mm=4, internal=True)
    external = circular_engagement_deg(cut_radius_mm=4.5, wall_radius_mm=5, cutter_diameter_mm=4, internal=False)
    assert external < straight < internal


def test_thread_milling_splits_radial_passes_when_deflection_binds():
    machine, material = load_machine_profile("pm728vt"), load_material_profile("aluminum")
    tool = ToolProfile(name="tm", tool_material="carbide", diameter_mm=4.5, flutes=3, stickout_mm=15,
                       flute_length_mm=2)
    strategy = load_strategy_profile("standard")
    single = calculate_thread_milling(machine, tool, material, strategy, major_diameter_mm=8, pitch_mm=1.25)
    assert single.valid and single.radial_passes == 1
    assert single.tool_center_feed_mm_min == pytest.approx(single.contour_feed_mm_min * (8 - 4.5) / 8)
    flimsy = replace(tool, stickout_mm=40, max_deflection_mm=.004)
    split = calculate_thread_milling(machine, flimsy, material, strategy, major_diameter_mm=8, pitch_mm=1.25)
    assert split.radial_passes > 1


@pytest.mark.parametrize("name", ["steel_1018", "steel_4140", "titanium", "aluminum_cast_high_silicon"])
def test_new_materials_load_and_calculate(name):
    material = load_material_profile(name)
    outcome = calculate(load_machine_profile("pm728vt"), ENDMILL, material, load_strategy_profile("standard"),
                        doc_mm=Range.fixed(1), woc_mm=Range.fixed(.5))
    assert outcome.defaults["surface_speed"].final_range.maximum > 0


def test_material_without_hss_data_explains_instead_of_key_error():
    hss = replace(ENDMILL, tool_material="hss")
    with pytest.raises(ValueError, match="no hss cutting data"):
        resolve_defaults(load_machine_profile("pm728vt"), hss, load_material_profile("aluminum_cast_high_silicon"),
                         load_strategy_profile("standard"))


def test_palette_machine_save_accepts_json_round_trip(tmp_path, monkeypatch):
    import json
    from dataclasses import asdict
    from mymill_feeds import workspace_cli
    machine = load_machine_profile("pm728vt")
    expected = json.loads(json.dumps(asdict(machine)))
    saved = {}
    monkeypatch.setattr(workspace_cli.YamlRepository, "save_machine", lambda self, rid, m: saved.update(m=m))
    monkeypatch.setattr(workspace_cli, "catalog", lambda: {})
    values = {key: getattr(machine, key) for key in workspace_cli.MACHINE_FIELDS}
    workspace_cli.save_machine("pm728vt", values, expected)
    assert saved["m"].name == "pm728vt"


def test_shank_and_shoulder_stiffen_micro_tools():
    micro = ToolProfile(name="m", tool_material="carbide", diameter_mm=0.8, flutes=2, stickout_mm=10,
                        flute_length_mm=3, modulus_gpa=517.0)
    necked = replace(micro, shank_diameter_mm=3.175, shoulder_length_mm=4)
    force = 2.0
    expected = force / (3 * 517000) * (3**3 / (math.pi * .64**4 / 64) + (4**3 - 3**3) / (math.pi * .8**4 / 64)
                                       + (10**3 - 4**3) / (math.pi * 3.175**4 / 64))
    assert _tip_deflection_mm(necked, force) == pytest.approx(expected)
    assert _tip_deflection_mm(necked, force) < _tip_deflection_mm(micro, force) / 5


def test_palette_falls_back_to_lighter_cut_instead_of_deflection_failure():
    # Finishing keeps the deflection limit; a flexible tool falls back to a lighter stepdown.
    from mymill_feeds.panel_cli import calculate_operation
    request = {"strategy": "contour2d", "aggressiveness": 50, "material": "a36_hot_rolled", "machine_profile": "mymill",
               "machine_limits": {}, "operation_context": {"ramp": None, "roughing_passes": False}, "max_woc_mm": 1.0,
               "tool": {"type": "flat end mill", "BMC": "hss", "unit": "millimeters",
                        "geometry": {"DC": 4.7625, "NOF": 2, "LCF": 12, "LB": 30}}}
    out = calculate_operation(request)
    result = out["result"]
    assert result["valid"] and result["doc_mm"] < .25 * 4.7625
    assert result["deflection_mm"] <= result["recommendation_diagnostics"]["limits"]["deflection"]["upper"] + 1e-12
    assert any("fallback" in w for w in out["warnings"])

def test_fusion_import_reads_shank_and_shoulder():
    from mymill_feeds.recipe_cli import _tool_from_record
    tool, _ = _tool_from_record({"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                                 "geometry": {"DC": .8, "NOF": 2, "LCF": 3, "LB": 10, "SFDM": 3.175,
                                              "shoulder-length": 4}}, index=0, default_tool_material="carbide")
    assert (tool.shank_diameter_mm, tool.shoulder_length_mm) == (3.175, 4)


def test_long_helical_engagement_is_nearly_steady():
    # 20 mm DOC on a 1/4in 30-degree cutter wraps ~208 degrees: force varies little.
    assert _peak_ratio_cached(3, 36, 208) < 1.25


def test_load_at_engaged_centroid_reduces_deep_cut_deflection():
    tool = replace(ENDMILL, stickout_mm=28, flute_length_mm=26, modulus_gpa=517.0)
    tip = _tip_deflection_mm(tool, 100.0)
    centroid = _tip_deflection_mm(tool, 100.0, load_from_tip_mm=10.0)
    # Uniform-section check: F a^2 (3L - a) / (6 E I) with a = L - c.
    uniform = replace(tool, flute_length_mm=28)
    a, length = 18.0, 28.0
    inertia = math.pi * (FLUTED_CORE_DIAMETER_RATIO * 6.35) ** 4 / 64
    assert _tip_deflection_mm(uniform, 100.0, 10.0) == pytest.approx(100 * a**2 * (3 * length - a) / (6 * 517000 * inertia))
    assert centroid < tip / 2


def test_deep_adaptive_keeps_full_stepdown_with_narrow_engagement():
    from mymill_feeds.panel_cli import calculate_operation
    request = {"strategy": "adaptive2d", "aggressiveness": 50, "material": "aluminum", "machine_profile": "pm728vt",
               "machine_limits": {}, "operation_context": {"ramp": None,"maximum_load_mm":1.29}, "max_doc_mm": 20.8, "max_woc_mm": 6.35,
               "tool": {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                        "geometry": {"DC": 6.35, "NOF": 3, "LCF": 26, "LB": 28, "SFDM": 6.35, "shoulder-length": 26}}}
    result = calculate_operation(request)["result"]
    # Deep-axial, light-radial: well past half the diameter, inside the 5-25% engagement band.
    assert result["doc_mm"] > 1.5 * 6.35
    assert .05 * 6.35 - 1e-9 <= result["woc_mm"] <= .25 * 6.35 + 1e-9


def test_report_policy_drops_deflection_limit_and_enforces_breakage():
    tool = replace(ENDMILL, stickout_mm=28, flute_length_mm=26)
    base = request(tool=tool, doc_mm=Range.fixed(12), woc_mm=Range.fixed(2.2), chipload_mm=Range.fixed(.06), adaptive=True)
    limited = cut(base)
    assert "deflection_max" in limited.violations
    reported = cut(replace(base, constraints=replace(base.constraints, deflection_policy="report")))
    assert "deflection_max" not in reported.violations and reported.valid
    assert reported.bending_stress_mpa > 0
    weak = replace(base, constraints=replace(base.constraints, deflection_policy="report", max_bending_stress_mpa=100))
    assert "bending_stress_max" in cut(weak).violations


def test_strategy_deflection_policy_inference():
    from mymill_feeds.models import StrategyProfile
    assert StrategyProfile(name="adaptive_roughing").resolved_deflection_policy == "report"
    assert StrategyProfile(name="profile_finishing").resolved_deflection_policy == "limit"
    assert StrategyProfile(name="profile_finishing", deflection_policy="report").resolved_deflection_policy == "report"


def test_palette_prefers_depth_and_preserves_peak_radial_engagement_for_roughing():
    from mymill_feeds.panel_cli import calculate_operation
    request = {"strategy": "adaptive2d", "aggressiveness": 50, "material": "aluminum", "machine_profile": "pm728vt",
               "machine_limits": {}, "operation_context": {"ramp": None,"maximum_load_mm":1.29}, "max_doc_mm": 20.8, "max_woc_mm": 6.35,
               "operation_engagement": {"doc_mm": 11.44, "woc_mm": 1.29},
               "tool": {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                        "geometry": {"DC": 6.35, "NOF": 3, "LCF": 26, "LB": 28, "SFDM": 6.35, "shoulder-length": 26}}}
    out = calculate_operation(request)
    assert 11.44<=out["result"]["doc_mm"]<=20.8
    assert out["depth_preference"]["target_mm"]==20.8
    assert out["result"]["woc_mm"]==1.29
    # Roughing holds deflection only to 4x the tool's limit.
    deflection = out["result"]["recommendation_diagnostics"]["limits"]["deflection"]
    assert deflection["upper"] == pytest.approx(4 * 0.0254) and deflection["value"] <= deflection["upper"]
    with pytest.raises(ValueError,match="peak engagement.*Max WOC"):
        calculate_operation({**request, "max_woc_mm": 1.0})


@pytest.mark.parametrize("context,expected", [
    ({}, (18.35, 1.59)),
    ({"cut_depth_mm": 18.12, "maximum_load_mm": 1.75}, (18.12, 1.75)),
    ({"cut_depth_mm": 30.0, "even_stepdowns": True}, (15.0, 1.59)),
    ({"cut_depth_mm": 30.0, "even_stepdowns": False}, (18.35, 1.59)),
    ({"maximum_load_mm": 1.0}, (18.35, 1.59)),
])
def test_operation_stepdown_and_woc_use_actual_toolpath_geometry(context, expected):
    from mymill_feeds.panel_cli import operation_stepdown_and_woc
    doc, woc, _ = operation_stepdown_and_woc({"doc_mm": 18.35, "woc_mm": 1.59}, context)
    assert (doc, woc) == pytest.approx(expected)
