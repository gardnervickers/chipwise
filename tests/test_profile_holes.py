import copy
import json
from dataclasses import asdict, replace
from pathlib import Path

import pytest

from mymill_feeds import profile_holes as holes
from mymill_feeds.holemaking import ReamingResult, TappingResult, ThreadMillResult
from mymill_feeds.models import Range
from mymill_feeds.native_backend import NativeBackendError
from mymill_feeds.path_feed import helical_circular_feed


CATALOG = json.loads((Path(__file__).parents[1] / "crates/chipwise-feeds/src/tables/cut_profiles.json").read_text())


def resolution(profile):
    return {"requested": profile, "suggested": profile, "resolved": profile,
            "source": "user", "catalog_version": CATALOG["catalog_version"],
            "profile": next(p for p in CATALOG["profiles"] if p["id"] == profile)}


def request(profile, **changes):
    data = {"material": "aluminum", "machine_profile": "mymill",
            "tool": {"type": "tap right hand", "BMC": "HSS", "unit": "millimeters",
                     "geometry": {"DC": 6, "TP": 1, "NOF": 3, "LCF": 12, "LB": 40}},
            "operation_context": {}}
    if profile == "thread_milling":
        data["tool"] = {"type": "thread mill", "BMC": "carbide", "unit": "millimeters",
                        "geometry": {"DC": 3, "NOF": 3, "LCF": 3, "LB": 12}}
        data["operation_context"] = {"major_diameter_mm": 10, "pitch_mm": 1,
                                     "internal": True, "thread_length_mm": 1,
                                     "compensation_type": "computer"}
        data["pilot_diameter_mm"] = 9
    if profile == "reaming":
        data["tool"] = {"type": "reamer", "BMC": "HSS", "unit": "millimeters",
                        "geometry": {"DC": 6, "NOF": 6, "LCF": 20, "LB": 40}}
        data["pilot_diameter_mm"] = 5.8
    return {**data, **changes}


@pytest.fixture
def native_calls(monkeypatch):
    calls = []
    monkeypatch.setattr(holes, "cut_profile_catalog", lambda: CATALOG)
    def native(kind, result_type, **options):
        calls.append((kind, options))
        if kind == "helical_circular_feed":
            return helical_circular_feed(**options)
        if kind == "calculate_tapping":
            rpm = 1000 + 1000 * options["speed_fraction"]
            return TappingResult(rpm=rpm, power_kw=.5*rpm/9549.29658551372, feed_mm_min=rpm * options["pitch_mm"],
                pitch_mm=options["pitch_mm"], surface_speed_m_min=30 * rpm / 2000,
                surface_speed_range_m_min=Range(15, 30), torque_nm=.5,
                available_torque_nm=2, spindle_range=None, valid=True,
                violations={}, warnings=[], reference_url="table")
        if kind == "calculate_thread_milling":
            cap = options.get("max_cutting_force_n")
            force = 100 if cap is None else cap * .9
            return ThreadMillResult(rpm=4000, surface_speed_m_min=60,
                feed_per_tooth_mm=.03, contour_feed_mm_min=1000 * force / 100,
                tool_center_feed_mm_min=700 * force / 100,
                radial_passes=1 if force > 90 else 4,
                radial_depth_per_pass_mm=.5413 if force > 90 else .5413 / 4,
                engagement_angle_deg=30, equivalent_woc_mm=.1,
                deflection_mm=.01, cutting_force_n=force, power_kw=force * 60 / 60000, torque_nm=.1,
                valid=True, violations={}, warnings=[], peak_cutting_force_n=force * 2)
        if kind == "calculate_reaming":
            rpm = 500 + 500 * options["speed_fraction"]
            return ReamingResult(rpm=rpm, feed_mm_min=rpm * .2, feed_per_rev_mm=.2,
                surface_speed_m_min=30 * rpm / 1000, surface_speed_range_m_min=Range(15, 30),
                feed_per_rev_range_mm=Range(.1, .3), stock_per_side_mm=.1,
                torque_nm=.1, available_torque_nm=2, power_kw=.1 * rpm / 9549.296585513721,
                spindle_range=None, valid=True, violations={}, warnings=[])
        raise AssertionError(kind)
    monkeypatch.setattr(holes, "_native", native)
    def select_helical_feed(*, contour_diameters_mm, **options):
        results = [helical_circular_feed(input_reference="contour_xy", contour_diameter_mm=d, **options)
                   for d in contour_diameters_mm]
        index = min(range(len(results)), key=lambda i: results[i].tool_center_3d_feed_mm_min)
        return {**results[index].as_dict(), "controlling_circle_index": index,
                "candidate_contact_diameters_mm": contour_diameters_mm,
                "shared_feed_scope": "all_modeled_contact_circles",
                "cutting_data_floor_scope": "modeled_reference_cut"}
    monkeypatch.setattr(holes, "select_helical_feed", select_helical_feed)
    return calls


def test_tapping_load_changes_synchronized_speed_without_claiming_torque_relief(native_calls):
    data = request("tapping")
    before = copy.deepcopy(data)
    low = holes.calculate_profile_hole(data, resolution("tapping"), 0)
    high = holes.calculate_profile_hole(data, resolution("tapping"), 100)
    assert data == before
    for result in (low, high):
        assert result["preset"]["cutting_feedrate_mm_min"] == result["preset"]["spindle_speed_rpm"]
        assert result["preset"]["feed_per_revolution_mm"] == 1
        assert result["load_diagnostics"]["torque_reduced_by_speed"] is False
        assert result["load_diagnostics"]["selected_torque_nm"] == .5
        assert all(v["role"] == "none" for v in result["plan"]["variables"].values())
    assert low["result"]["rpm"] < high["result"]["rpm"]
    assert low["result"]["power_kw"] < high["result"]["power_kw"]
    assert low["resolved_bounds"]["process_geometry"]["tap_drill_basis"] == "standard_D_minus_pitch_assumption"
    assert all(options["tap_drill_mm"] == 5 for _, options in native_calls)


def test_tapping_declared_pilot_and_pitch_consistency(native_calls):
    data = request("tapping", pilot_diameter_mm=5.1)
    result = holes.calculate_profile_hole(data, resolution("tapping"), 50)
    assert result["resolved_bounds"]["process_geometry"]["tap_drill_mm"] == 5.1
    data["operation_context"]["pitch_mm"] = .8
    with pytest.raises(ValueError, match="pitch.*differ"):
        holes.calculate_profile_hole(data, resolution("tapping"), 50)


@pytest.mark.parametrize("percent,fraction", [(0, .35), (25, .55), (50, .75), (100, 1)])
def test_thread_force_budget_has_stable_reference_and_native_cap(native_calls, percent, fraction):
    result = holes.calculate_profile_hole(request("thread_milling"), resolution("thread_milling"), percent)
    load = result["load_diagnostics"]
    assert load["reference_force_n"] == 100
    assert load["budget_fraction"] == pytest.approx(fraction)
    assert load["force_budget_n"] == pytest.approx(100 * fraction)
    assert load["selected_force_n"] <= load["force_budget_n"]
    assert load["peak_force_is_budgeted"] is False
    assert result["preset"]["doc_mm"] == 1  # legacy specialized pitch, not a DOC command
    assert result["preset"]["radial_passes"] >= 1
    assert result["plan"]["variables"]["doc"]["role"] == "none"
    assert result["plan"]["variables"]["woc"]["role"] == "none"
    calls = [options for kind, options in native_calls if kind == "calculate_thread_milling"]
    assert calls[0].get("max_cutting_force_n") is None
    if percent < 100:
        assert calls[1]["max_cutting_force_n"] == pytest.approx(100 * fraction)
    assert all("chipload" not in options for options in calls)


def test_thread_reference_does_not_come_from_current_depth_width_or_old_intensity(native_calls):
    a = request("thread_milling", max_doc_mm=.01, max_woc_mm=.01, aggressiveness=0)
    b = request("thread_milling", max_doc_mm=999, max_woc_mm=999, aggressiveness=100)
    left = holes.calculate_profile_hole(a, resolution("thread_milling"), 50)
    right = holes.calculate_profile_hole(b, resolution("thread_milling"), 50)
    assert left["load_diagnostics"] == right["load_diagnostics"]
    assert left["resolved_bounds"] == right["resolved_bounds"]


@pytest.mark.parametrize("internal", [True, False])
def test_thread_profile_keeps_model_xy_feed_and_programs_native_3d_helix(native_calls, internal):
    data = request("thread_milling")
    data["operation_context"].update(major_diameter_mm=3.5, pitch_mm=.25, internal=internal)
    data.pop("pilot_diameter_mm")
    out = holes.calculate_profile_hole(data, resolution("thread_milling"), 100)
    helix = out["helical_feed"]
    assert out["feed_reference"] == "tool_center_3d"
    assert out["model_feed_reference"] == "contour_xy"
    assert out["result"]["feed_mm_min"] == out["result"]["contour_feed_mm_min"] == 1000
    assert helix["contour_xy_feed_mm_min"] == 1000
    assert helix["axial_pitch_mm_per_orbit"] == .25
    assert helix["side"] == ("internal" if internal else "external")
    assert helix["tool_center_3d_feed_mm_min"] > helix["tool_center_xy_feed_mm_min"]
    assert out["preset"]["cutting_feedrate_mm_min"] == helix["tool_center_3d_feed_mm_min"]
    assert out["preset"]["lead_in_feedrate_mm_min"] == pytest.approx(helix["tool_center_3d_feed_mm_min"] * .6)
    assert out["preset"]["lead_out_feedrate_mm_min"] == out["preset"]["lead_in_feedrate_mm_min"]
    assert out["preset"]["plunge_feedrate_mm_min"] == pytest.approx(helix["tool_center_3d_feed_mm_min"] / 3)
    assert out["load_diagnostics"]["selected_force_n"] == 100


def test_thread_profile_external_helix_above_machine_feed_is_rejected_without_clamp(native_calls):
    data = request("thread_milling", machine_limits={"max_feed_mm_min": 1300.1})
    data["operation_context"].update(internal=False, pitch_mm=10)
    with pytest.raises(ValueError, match="tool-center 3D helix feed.*exceeds the machine feed limit"):
        holes.calculate_profile_hole(data, resolution("thread_milling"), 100)
    solver = [options for kind, options in native_calls if kind == "calculate_thread_milling"]
    assert len(solver) == 1  # No lower-feed retry that could discard declared floors.


@pytest.mark.parametrize("internal", [True, False])
def test_thread_shared_feed_bounds_all_selected_native_radial_pass_circles(native_calls, internal):
    import math
    data = request("thread_milling")
    data.pop("pilot_diameter_mm")
    data["operation_context"].update(major_diameter_mm=4.5, internal=internal)
    out = holes.calculate_profile_hole(data, resolution("thread_milling"), 50)
    result, helix = out["result"], out["helical_feed"]
    n, step = result["radial_passes"], result["radial_depth_per_pass_mm"]
    assert n == 4
    expected = ([4.5 - 2*n*step + 2*k*step for k in range(1, n+1)] if internal else
                [4.5 - 2*k*step for k in range(1, n+1)])
    assert helix["candidate_contact_diameters_mm"] == pytest.approx(expected)
    command = out["preset"]["cutting_feedrate_mm_min"]
    inferred_contour_feeds = []
    for diameter in expected:
        center = diameter - 3 if internal else diameter + 3
        length = math.hypot(math.pi * center, 1)
        inferred_contour_feeds.append(command * math.pi * diameter / length)
    assert max(inferred_contour_feeds) == pytest.approx(result["contour_feed_mm_min"])
    assert all(feed <= result["contour_feed_mm_min"] * (1+1e-12) for feed in inferred_contour_feeds)
    assert min(inferred_contour_feeds) < result["contour_feed_mm_min"]
    assert helix["controlling_circle_index"] == 0
    assert out["load_diagnostics"]["cutting_data_floor_scope"] == helix["cutting_data_floor_scope"]
    assert any("other passes may run at lower peripheral feed" in text for text in out["warnings"])


def test_thread_undersized_pilot_does_not_hide_extra_stock(native_calls):
    with pytest.raises(ValueError, match=r"8.9174.*extra stock"):
        holes.calculate_profile_hole(request("thread_milling", pilot_diameter_mm=8.8),
                                     resolution("thread_milling"), 50)
    assert native_calls == []


def test_missing_thread_geometry_is_actionable(native_calls):
    data = request("thread_milling")
    del data["operation_context"]["pitch_mm"]
    with pytest.raises(holes.MissingProfileInputs) as failure:
        holes.calculate_profile_hole(data, resolution("thread_milling"), 50)
    assert failure.value.payload["missing_profile_inputs"][0]["key"] == "operation_context.pitch_mm"


def test_thread_flute_assumption_is_visible_and_not_from_source_stepdown(native_calls):
    data = request("thread_milling")
    data["operation_context"].pop("thread_length_mm")
    result = holes.calculate_profile_hole(data, resolution("thread_milling"), 50)
    geometry = result["resolved_bounds"]["process_geometry"]
    assert geometry["engaged_length_mm"] == 3
    assert geometry["engaged_length_basis"] == "usable_flute_assumption"


def test_reaming_requires_explicit_pilot_instead_of_solid_drill_model(native_calls):
    data = request("reaming")
    data.pop("pilot_diameter_mm")
    with pytest.raises(holes.MissingProfileInputs) as failure:
        holes.calculate_profile_hole(data, resolution("reaming"), 50)
    assert failure.value.payload["missing_profile_inputs"][0]["key"] == "pilot_diameter_mm"
    assert native_calls == []


def test_reaming_speed_changes_power_not_fixed_feed_per_rev_or_torque(native_calls):
    low = holes.calculate_profile_hole(request("reaming"), resolution("reaming"), 0)
    high = holes.calculate_profile_hole(request("reaming"), resolution("reaming"), 100)
    assert low["result"]["rpm"] < high["result"]["rpm"]
    assert low["result"]["power_kw"] < high["result"]["power_kw"]
    assert low["result"]["torque_nm"] == high["result"]["torque_nm"]
    assert low["preset"]["feed_per_revolution_mm"] == high["preset"]["feed_per_revolution_mm"] == .2
    assert low["load_diagnostics"]["force_budget_n"] is None
    assert low["resolved_bounds"]["engagement_basis"] == "declared_reaming_annulus"
    assert all(options["feed_fraction"] == .5 for _, options in native_calls)


def test_null_auto_fields_use_explicit_operation_context_pilot_and_depth(native_calls):
    data = request("reaming", pilot_diameter_mm=None, hole_depth_mm=None,
                   operation_context={"pilot_diameter_mm": 5.8, "hole_depth_mm": 12})
    result = holes.calculate_profile_hole(data, resolution("reaming"), 50)
    assert result["resolved_bounds"]["process_geometry"]["hole_depth_mm"] == 12


def test_direct_specialized_transport_does_not_use_python_backend_fallback(monkeypatch):
    from mymill_feeds import holemaking
    monkeypatch.setenv("FUSION_CAM_FEEDS_BACKEND", "rust")
    monkeypatch.delenv("FUSION_CAM_FEEDS_NATIVE", raising=False)
    monkeypatch.setattr(holemaking, "calculate_tapping", lambda *a, **k: pytest.fail("Python fallback"))
    with pytest.raises(NativeBackendError, match="not configured"):
        holes.calculate_profile_hole(request("tapping"), resolution("tapping"), 50)


def test_native_errors_are_not_replaced_with_source_data_or_python_math(monkeypatch):
    monkeypatch.setattr(holes, "dispatch", lambda *a: {"ok": False, "error": {"type": "ValueError", "message": "native rejected geometry"}})
    with pytest.raises(ValueError, match="native rejected geometry"):
        holes._native("calculate_tapping", TappingResult, machine=None, material=None)


def test_thread_average_force_is_part_of_the_native_result():
    thread = ThreadMillResult(rpm=4000, surface_speed_m_min=60, feed_per_tooth_mm=.03,
        contour_feed_mm_min=1000, tool_center_feed_mm_min=700, radial_passes=1,
        radial_depth_per_pass_mm=.5, engagement_angle_deg=30, equivalent_woc_mm=.1,
        deflection_mm=.01, cutting_force_n=100, power_kw=.1, torque_nm=.1, valid=True, violations={}, warnings=[])
    assert thread.cutting_force_n == 100
    assert "cutting_force_n" in asdict(thread)
    assert "cutting_force_n" in thread.as_dict()


@pytest.mark.parametrize("percent", [-1, 101, float("nan"), float("inf"), True])
def test_invalid_load_is_refused(native_calls, percent):
    with pytest.raises(ValueError, match="Cut load"):
        holes.calculate_profile_hole(request("tapping"), resolution("tapping"), percent)


@pytest.mark.parametrize("profile,strategy,cycle,allowed", [
    ("tapping", "drill", "tapping", True),
    ("tapping", "drill", "right-tapping-with-chip-breaking", True),
    ("tapping", "drill", "drilling", False),
    ("tapping", "bore", "tapping", False),
    ("tapping", "drill", None, False),
    ("reaming", "drill", "reaming", True),
    ("reaming", "drill", "boring", False),
    ("reaming", "drill", "drilling", False),
    ("reaming", "drill", None, False),
    ("thread_milling", "thread", None, True),
    ("thread_milling", "thread_milling", None, False),
    ("thread_milling", "contour2d", None, False),
    ("thread_milling", "bore", None, False),
])
def test_known_native_process_must_match_the_selected_specialized_profile(profile, strategy, cycle, allowed):
    data = request(profile, strategy=strategy, capabilities={"supported": True})
    data["operation_context"]["cycle_type"] = cycle
    reason = holes.profile_hole_context_reason(data, resolution(profile))
    assert (reason is None) is allowed
    if not allowed:
        assert "Existing cutting data" in reason


def test_capability_metadata_prevents_headless_declaration_from_hiding_unknown_native_cycle():
    data = request("tapping", strategy="drill")
    assert holes.profile_hole_context_reason(data, resolution("tapping")) is None
    data["capabilities"] = {"supported": True}
    assert holes.profile_hole_context_reason(data, resolution("tapping"))


def test_wrong_native_process_is_rejected_before_any_cutting_rpc(native_calls):
    data = request("tapping", strategy="drill", operation_context={"cycle_type": "drilling"})
    with pytest.raises(ValueError, match="matching native"):
        holes.calculate_profile_hole(data, resolution("tapping"), 50)
    assert native_calls == []


def test_thread_budget_failure_exposes_structured_diagnostics(native_calls, monkeypatch):
    original = holes._native
    def fail_budget(kind, cls, **options):
        out = original(kind, cls, **options)
        return replace(out, valid=False, violations={"cutting_force_max": 1}) if options.get("max_cutting_force_n") else out
    monkeypatch.setattr(holes, "_native", fail_budget)
    with pytest.raises(holes.ProfileHoleInfeasible) as failure:
        holes.calculate_profile_hole(request("thread_milling"), resolution("thread_milling"), 50)
    load = failure.value.payload["load_diagnostics"]
    assert load["status"] == "budget_infeasible"
    assert load["force_budget_n"] == 75
    assert load["cutting_data_floors_preserved"]


def test_reaming_does_not_silently_ignore_an_unsupported_explicit_speed_range(native_calls):
    data = request("reaming", surface_speed_m_min={"minimum": 10, "maximum": 20})
    with pytest.raises(ValueError, match="cutting-speed range is not supported"):
        holes.calculate_profile_hole(data, resolution("reaming"), 50)
    assert native_calls == []


def test_thread_milling_alias_is_only_a_headless_declaration(native_calls):
    data = request("thread_milling", strategy="thread_milling")
    assert holes.profile_hole_context_reason(data, resolution("thread_milling")) is None
    data["capabilities"] = {"supported": True}
    assert holes.profile_hole_context_reason(data, resolution("thread_milling"))


@pytest.mark.parametrize("chip", [.001, .5])
def test_explicit_thread_chipload_range_reaches_reference_and_selected_solver(native_calls, chip):
    data = request("thread_milling", chipload_mm={"minimum": chip, "maximum": chip})
    result = holes.calculate_profile_hole(data, resolution("thread_milling"), 50)
    calls = [options for kind, options in native_calls if kind == "calculate_thread_milling"]
    assert len(calls) == 2
    assert all(options["chipload"] == Range.fixed(chip) for options in calls)
    assert result["resolved_bounds"]["chipload_mm"] == {"minimum": chip, "maximum": chip}


@pytest.mark.parametrize("profile", ["tapping", "thread_milling", "reaming"])
@pytest.mark.parametrize("key,value", [
    ("max_deflection_mm", 1e-8), ("max_bending_stress_mpa", 1),
    ("max_cusp_height_mm", .001), ("min_relative_tool_life", .99),
    ("deflection_policy", "report"), ("workholding_mode", "light"),
])
def test_unsupported_explicit_cutting_limits_are_refused_not_discarded(native_calls, profile, key, value):
    with pytest.raises(ValueError, match=key):
        holes.calculate_profile_hole(request(profile, **{key: value}), resolution(profile), 50)
    assert native_calls == []


@pytest.mark.parametrize("profile", ["tapping", "reaming"])
@pytest.mark.parametrize("key,value", [
    ("chipload_mm", {"minimum": .001, "maximum": .001}),
    ("max_cutting_force_n", .001), ("radial_chip_thinning", True),
])
def test_non_thread_specialized_solver_refuses_unenforceable_force_or_chip_overrides(native_calls, profile, key, value):
    with pytest.raises(ValueError, match=key):
        holes.calculate_profile_hole(request(profile, **{key: value}), resolution(profile), 50)
    assert native_calls == []


def test_thread_explicit_force_ceiling_applies_to_reference_and_selected_budget(native_calls):
    result = holes.calculate_profile_hole(request("thread_milling", max_cutting_force_n=10),
                                         resolution("thread_milling"), 50)
    calls = [options for kind, options in native_calls if kind == "calculate_thread_milling"]
    assert calls[0]["max_cutting_force_n"] == 10
    assert calls[1]["max_cutting_force_n"] <= 10
    assert result["load_diagnostics"]["selected_force_n"] <= 10


@pytest.mark.parametrize("profile", ["tapping", "reaming"])
def test_known_programmed_depth_cannot_exceed_explicit_projection(native_calls, profile):
    data = request(profile, hole_depth_mm=12, tool_values={"stickout_mm": 5})
    with pytest.raises(ValueError, match=r"depth \(12 mm\).*projection \(5 mm\)"):
        holes.calculate_profile_hole(data, resolution(profile), 50)
    assert native_calls == []


def test_context_programmed_depth_is_not_hidden_by_a_smaller_user_model_depth(native_calls):
    data = request("reaming", hole_depth_mm=2, tool_values={"stickout_mm": 5},
                   operation_context={"hole_depth_mm": 12})
    with pytest.raises(ValueError, match=r"depth \(12 mm\).*projection \(5 mm\)"):
        holes.calculate_profile_hole(data, resolution("reaming"), 50)


def test_reamer_short_flutes_are_not_mistaken_for_total_tool_reach(native_calls):
    data = request("reaming", hole_depth_mm=12, tool_values={"stickout_mm": 20})
    data["tool"]["geometry"]["LCF"] = 2
    result = holes.calculate_profile_hole(data, resolution("reaming"), 50)
    reach = result["resolved_bounds"]["reach_check"]
    assert reach["declared_projection_mm"] == 20
    assert reach["known_programmed_depth_mm"] == 12
    assert not reach["flute_length_used_as_total_reach"]
    assert not result["load_diagnostics"]["reach_unverified"]


def test_missing_projection_is_explicitly_unverified_without_flute_reach_inference(native_calls):
    data = request("reaming", hole_depth_mm=12)
    data["tool"]["geometry"].pop("LB")
    result = holes.calculate_profile_hole(data, resolution("reaming"), 50)
    reach = result["resolved_bounds"]["reach_check"]
    assert reach["declared_projection_mm"] is None
    assert result["load_diagnostics"]["reach_unverified"]
    assert any("reach is unverified" in warning for warning in result["warnings"])


def test_body_length_proxy_is_checked_but_not_claimed_physically_verified(native_calls):
    data = request("tapping", hole_depth_mm=12)
    result = holes.calculate_profile_hole(data, resolution("tapping"), 50)
    reach = result["resolved_bounds"]["reach_check"]
    assert reach["known_depth_within_declared_projection"]
    assert reach["projection_basis"] == "body_length_proxy"
    assert result["load_diagnostics"]["reach_unverified"]


@pytest.mark.parametrize("tool_type", ["flat end mill", "bull nose end mill"])
def test_public_thread_profile_requires_a_thread_form_cutter(native_calls, tool_type):
    data = request("thread_milling")
    data["tool"]["type"] = tool_type
    with pytest.raises(ValueError, match="actual thread mill"):
        holes.calculate_profile_hole(data, resolution("thread_milling"), 50)
    assert native_calls == []


@pytest.mark.parametrize("profile,ceiling", [("tapping", .5), ("reaming", .1)])
def test_fixed_process_feed_cannot_ignore_an_explicit_feed_per_rev_ceiling(native_calls, profile, ceiling):
    with pytest.raises(ValueError, match="drill_feed_per_rev_mm ceiling"):
        holes.calculate_profile_hole(request(profile, drill_feed_per_rev_mm=ceiling), resolution(profile), 50)


@pytest.mark.parametrize("profile,ceiling", [("tapping", 1), ("reaming", .3)])
def test_compatible_fixed_process_feed_ceiling_is_recorded_and_preserved(native_calls, profile, ceiling):
    out = holes.calculate_profile_hole(request(profile, drill_feed_per_rev_mm=ceiling), resolution(profile), 50)
    assert out["preset"]["feed_per_revolution_mm"] <= ceiling
    assert out["resolved_bounds"]["explicit_feed_per_rev_ceiling_mm"] == ceiling


def test_declared_projection_unit_conversion_and_override_precedence(native_calls):
    data = request("reaming", hole_depth_mm=12, tool_values={"stickout_mm": 20})
    data["tool"]["unit"] = "inches"
    data["tool"]["geometry"].update(DC=6/25.4, LCF=2/25.4, LB=5/25.4)
    out = holes.calculate_profile_hole(data, resolution("reaming"), 50)
    assert out["resolved_bounds"]["reach_check"]["declared_projection_mm"] == 20
    data.pop("tool_values")
    with pytest.raises(ValueError, match=r"projection \(5 mm\)"):
        holes.calculate_profile_hole(data, resolution("reaming"), 50)
