"""Real native checks for specialized explicit limits and declared reach.

These model acceptance fixtures do not certify a physical machining recipe.
The normal test configuration supplies frozen machine profiles.
"""
from pathlib import Path

import pytest

from mymill_feeds import engine, holemaking
from mymill_feeds.panel_cli import calculate_operation
from mymill_feeds.profile_holes import ProfileHoleInfeasible
from mymill_feeds.profile_holes import _native
from mymill_feeds.path_feed import HelicalFeedResult


@pytest.fixture(autouse=True)
def native_only(monkeypatch):
    binary = Path(__file__).parents[1] / "target/release/chipwise-feeds-native"
    assert binary.is_file(), "Build the source-compatible release native backend before these tests"
    monkeypatch.setenv("FUSION_CAM_FEEDS_NATIVE", str(binary))
    monkeypatch.delenv("FUSION_CAM_FEEDS_NATIVE_SHA256", raising=False)
    # The new facade requires native transport even when this legacy switch
    # requests Python.  A missing native implementation must not call references.
    monkeypatch.setenv("FUSION_CAM_FEEDS_BACKEND", "python")
    def poisoned(*args, **kwargs):
        pytest.fail("Specialized profile called Python cutting math")
    for name in ("calculate_tapping", "calculate_thread_milling", "calculate_reaming"):
        monkeypatch.setattr(holemaking, name, poisoned)
    monkeypatch.setattr(engine, "evaluate_cut", poisoned)


def request(profile, **changes):
    data = {"strategy": "drill", "cutting_profile": profile, "cut_load_percent": 100,
            "material": "aluminum", "machine_profile": "mymill",
            "tool": {"type": "tap right hand", "BMC": "HSS", "unit": "millimeters",
                     "geometry": {"DC": 6, "TP": 1, "NOF": 3, "LCF": 12, "LB": 40}},
            "operation_context": {"cycle_type": "tapping"}}
    if profile == "thread_milling":
        data.update(strategy="thread", pilot_diameter_mm=9,
            tool={"type": "thread mill", "BMC": "carbide", "unit": "millimeters",
                  "geometry": {"DC": 3, "NOF": 3, "LCF": 3, "LB": 12}},
            operation_context={"major_diameter_mm": 10, "pitch_mm": 1, "internal": True,
                               "thread_length_mm": 1, "compensation_type": "computer"})
    elif profile == "reaming":
        data.update(pilot_diameter_mm=5.8,
            tool={"type": "reamer", "BMC": "HSS", "unit": "millimeters",
                  "geometry": {"DC": 6, "NOF": 6, "LCF": 2, "LB": 40}},
            operation_context={"cycle_type": "reaming", "hole_depth_mm": 12})
    return {**data, **changes}


def test_native_thread_explicit_chipload_changes_the_actual_solved_point():
    normal = calculate_operation(request("thread_milling"))
    low = calculate_operation(request("thread_milling", chipload_mm={"minimum": .001, "maximum": .001}))
    assert low["ok"]
    assert low["resolved_bounds"]["chipload_mm"] == {"minimum": .001, "maximum": .001}
    assert low["preset"]["cutting_feedrate_mm_min"] < normal["preset"]["cutting_feedrate_mm_min"] / 5
    assert low["load_diagnostics"]["reference_force_n"] < normal["load_diagnostics"]["reference_force_n"]


def test_native_thread_unworkable_explicit_chipload_does_not_reuse_the_old_point():
    with pytest.raises(ProfileHoleInfeasible) as failure:
        calculate_operation(request("thread_milling", chipload_mm={"minimum": .5, "maximum": .5}))
    assert failure.value.payload["load_diagnostics"]["status"] == "reference_infeasible"


def test_native_thread_explicit_force_cap_is_intersected_with_profile_budget():
    out = calculate_operation(request("thread_milling", max_cutting_force_n=4, cut_load_percent=50))
    load = out["load_diagnostics"]
    assert out["ok"] and load["selected_force_n"] <= load["force_budget_n"] <= 4
    assert out["resolved_bounds"]["explicit_max_cutting_force_n"] == 4


@pytest.mark.parametrize("profile", ["tapping", "thread_milling", "reaming"])
def test_native_public_profile_refuses_unsupported_deflection_limit(profile):
    with pytest.raises(ValueError, match="max_deflection_mm"):
        calculate_operation(request(profile, max_deflection_mm=1e-8))


@pytest.mark.parametrize("profile", ["tapping", "reaming"])
def test_native_known_depth_beyond_explicit_projection_is_not_a_success(profile):
    with pytest.raises(ValueError, match="exceeds the declared tool projection"):
        calculate_operation(request(profile, hole_depth_mm=12, tool_values={"stickout_mm": 5}))


def test_native_reamer_projection_is_independent_of_short_cutting_flutes():
    out = calculate_operation(request("reaming", tool_values={"stickout_mm": 20}))
    assert out["ok"]
    reach = out["resolved_bounds"]["reach_check"]
    assert reach["known_programmed_depth_mm"] == 12
    assert reach["declared_projection_mm"] == 20
    assert not reach["flute_length_used_as_total_reach"]
    assert not out["load_diagnostics"]["reach_unverified"]


def test_native_missing_projection_stays_explicitly_unverified():
    data = request("reaming")
    data["tool"]["geometry"].pop("LB")
    out = calculate_operation(data)
    assert out["ok"] and out["load_diagnostics"]["reach_unverified"]
    assert out["resolved_bounds"]["reach_check"]["declared_projection_mm"] is None


def test_public_thread_profile_refuses_an_ordinary_endmill_even_if_math_proxy_exists():
    data = request("thread_milling")
    data["tool"]["type"] = "flat end mill"
    with pytest.raises(ValueError, match="does not support cutter family|actual thread mill"):
        calculate_operation(data)


def test_native_thread_radial_pass_ceiling_is_not_relaxed_to_fit_a_lighter_budget():
    with pytest.raises(ProfileHoleInfeasible) as failure:
        calculate_operation(request("thread_milling", max_radial_passes=1, cut_load_percent=0))
    assert failure.value.payload["load_diagnostics"]["status"] == "budget_infeasible"
    assert "within 1 radial passes" in str(failure.value)


@pytest.mark.parametrize("side", ["internal", "external"])
@pytest.mark.parametrize("pitch", [0, .25, 2])
def test_native_thread_feed_conversion_near_cutter_diameter_keeps_orbit_time(side, pitch):
    # Isolated kinematics include zero pitch as a planar compatibility check;
    # a public thread recipe still requires a strictly positive thread pitch.
    out = _native("helical_circular_feed", HelicalFeedResult,
        feed_mm_min=500, input_reference="contour_xy", contour_diameter_mm=3.1,
        cutter_diameter_mm=3, side=side, axial_pitch_mm_per_orbit=pitch,
        max_feed_mm_min=10000)
    import math
    orbit = math.pi * 3.1 / 500
    center_xy = math.pi * (.1 if side == "internal" else 6.1)
    assert out.orbit_time_min == pytest.approx(orbit)
    assert out.tool_center_3d_feed_mm_min == pytest.approx(math.hypot(center_xy, pitch) / orbit)
    if pitch == 0:
        assert out.tool_center_3d_feed_mm_min == pytest.approx(out.tool_center_xy_feed_mm_min)
    else:
        assert out.tool_center_3d_feed_mm_min > out.tool_center_xy_feed_mm_min


def test_native_profile_thread_programs_3d_helix_while_force_uses_model_xy_feed():
    out = calculate_operation(request("thread_milling"))
    helix = out["helical_feed"]
    assert out["feed_reference"] == "tool_center_3d"
    assert out["model_feed_reference"] == "contour_xy"
    assert out["result"]["feed_mm_min"] == helix["contour_xy_feed_mm_min"]
    assert out["result"]["tool_center_feed_mm_min"] == pytest.approx(helix["tool_center_xy_feed_mm_min"])
    assert out["preset"]["cutting_feedrate_mm_min"] == helix["tool_center_3d_feed_mm_min"]
    assert out["preset"]["cutting_feedrate_mm_min"] > out["result"]["tool_center_feed_mm_min"]


def test_native_external_thread_3d_feed_cap_refuses_without_changing_the_cut():
    data = request("thread_milling")
    data["operation_context"]["internal"] = False
    baseline = calculate_operation(data)
    helix = baseline["helical_feed"]
    data["machine_limits"] = {"max_feed_mm_min": (helix["tool_center_xy_feed_mm_min"] + helix["tool_center_3d_feed_mm_min"]) / 2}
    with pytest.raises(ValueError, match="tool-center 3D helix feed.*exceeds the machine feed limit"):
        calculate_operation(data)


@pytest.mark.parametrize("internal", [True, False])
def test_native_thread_multiple_passes_bound_model_feed_at_every_contact_circle(internal):
    import math
    data = request("thread_milling", cut_load_percent=0)
    data.pop("pilot_diameter_mm")
    data["operation_context"].update(major_diameter_mm=4.5, internal=internal)
    out = calculate_operation(data)
    result, helix = out["result"], out["helical_feed"]
    n, step = result["radial_passes"], result["radial_depth_per_pass_mm"]
    assert n > 1
    expected = ([4.5 - 2*n*step + 2*k*step for k in range(1, n+1)] if internal else
                [4.5 - 2*k*step for k in range(1, n+1)])
    assert helix["candidate_contact_diameters_mm"] == pytest.approx(expected)
    command = out["preset"]["cutting_feedrate_mm_min"]
    feeds = [command * math.pi*d / math.hypot(math.pi*(d-3 if internal else d+3), 1)
             for d in expected]
    assert max(feeds) == pytest.approx(result["contour_feed_mm_min"])
    assert all(feed <= result["contour_feed_mm_min"]*(1+1e-12) for feed in feeds)
    assert min(feeds) < result["contour_feed_mm_min"]
    assert helix["controlling_circle_index"] == 0
    assert result["feed_mm_min"] == result["contour_feed_mm_min"]
