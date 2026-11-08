"""Entry-phase policies: preserve geometry, distinguish reference from capability."""
from copy import deepcopy
from pathlib import Path
from types import SimpleNamespace
import math

import pytest

from mymill_feeds import profile_entry as entry
from mymill_feeds.models import ToolProfile
from mymill_feeds.native_backend import NativeBackendError
from mymill_feeds.profiles import load_machine_profile, load_material_profile
from mymill_feeds.ramp_feed import adaptive_ramp_feed


def inputs():
    machine = load_machine_profile("pm728vt")
    tool = ToolProfile(name="entry-test", tool_material="carbide", diameter_mm=6.35,
                       flutes=3, stickout_mm=25, flute_length_mm=18)
    material = load_material_profile("aluminum")
    data = dict(strategy="adaptive2d", cut_load_percent=50, operation_context={"ramp":dict(
        enabled=True, type="helix", angle_deg=2, min_center_diameter_mm=3.175,
        max_center_diameter_mm=6.0325, taper_angle_deg=1, max_stepdown_mm=1,
        source_feed_mm_min=175, feed_reference="tool_center_3d")})
    payload = dict(ok=True, preset=dict(spindle_speed_rpm=4000, cutting_feedrate_mm_min=900,
        plunge_feedrate_mm_min=150, ramp_feedrate_mm_min=175),
        result=dict(plunge_mm_min=150), load_diagnostics=dict(cut_load_percent=50,status="applied",force_budget_n=100.), warnings=[])
    profile = dict(id="roughing", process="milling", entry_policy=dict(profile="slotting",
        chipload_scale=1., angle_policy="preserve", scope="configured_entry_reference"))
    return data, payload, dict(machine=machine, tool=tool, material=material, profile=profile)


@pytest.fixture
def modeled_reference(monkeypatch):
    calls = []
    monkeypatch.setattr(entry, "adaptive_ramp_feed", adaptive_ramp_feed)

    def calculate(machine, tool, material, strategy, **kw):
        calls.append(kw)
        cut = SimpleNamespace(valid=True, rpm=4000., doc_mm=kw["fixed_doc_mm"],
                              woc_mm=tool.diameter_mm, radial_chip_thinning_factor=1.,
                              feed_mm_min=600., as_dict=lambda: {"valid":True, "feed_mm_min":600.})
        return SimpleNamespace(result=cut, error=None, load_diagnostics=dict(status="applied"),
                               profile_resolution=dict(resolved="slotting"))
    monkeypatch.setattr(entry, "calculate_profiled", calculate)
    return calls


def test_entry_reference_fixes_actual_pitch_fullwidth_and_cutting_rpm(modeled_reference):
    data, payload, kw = inputs(); before = deepcopy(data)
    result = entry.apply_profile_entry(data, payload, **kw)
    ramp = result["ramp_feed"]; call, = modeled_reference
    assert call["fixed_doc_mm"] == call["min_doc_mm"] == call["max_doc_mm"] == ramp["pitch_ceiling_mm_per_orbit"]
    assert call["fixed_woc_mm"] == 6.35
    assert call["radial_chip_thinning"] is False
    assert call["surface_speed"].is_fixed
    assert call["surface_speed"].minimum == pytest.approx(math.pi*6.35*4000/1000)
    assert call["cutting_profile"] == "slotting" and call["cut_load_percent"] == 50
    assert call["shared_force_budget_n"] == 100.
    assert ramp["status"] == "estimated" and ramp["slotting_reference_validated"]
    assert result["preset"]["ramp_feedrate_mm_min"] == pytest.approx(600/3)
    assert result["preset"]["plunge_feedrate_mm_min"] == 150
    assert not ramp["entry_load_validated"] and not ramp["ramp_capability_confirmed"]
    assert data == before


def test_resolved_milling_can_use_explicit_helix_on_other_operation(modeled_reference):
    data, payload, kw = inputs(); data["strategy"] = "pocket2d"
    out = entry.apply_profile_entry(data, payload, **kw)
    assert out["ramp_feed"]["status"] == "estimated"
    assert modeled_reference[0]["operation"] == "pocket2d"


@pytest.mark.parametrize("changed", [dict(enabled=False), dict(type="plunge"),
    dict(angle_deg=4), dict(min_center_diameter_mm=None), dict(feed_reference=None)])
def test_unknown_or_unsupported_entry_preserves_source_without_load_solve(changed, modeled_reference):
    data, payload, kw = inputs(); data["operation_context"]["ramp"].update(changed)
    out = entry.apply_profile_entry(data, payload, **kw)
    assert out["preset"]["ramp_feedrate_mm_min"] == 175
    assert out["ramp_feed"]["status"] == "preserved"
    assert not modeled_reference


def test_no_source_ramp_is_not_invented(modeled_reference):
    data, payload, kw = inputs(); data["operation_context"] = {}
    del payload["preset"]["ramp_feedrate_mm_min"]
    out = entry.apply_profile_entry(data, payload, **kw)
    assert "ramp_feedrate_mm_min" not in out["preset"]
    assert out["ramp_feed"]["status"] == "unavailable"


def test_failed_reference_keeps_entry_geometry_and_feed(monkeypatch, modeled_reference):
    def impossible(*args, **kwargs):
        return SimpleNamespace(result=None, error="selected load budget has no feasible cut",
            load_diagnostics=dict(status="budget_infeasible"), profile_resolution=dict(resolved="slotting"))
    monkeypatch.setattr(entry, "calculate_profiled", impossible)
    data, payload, kw = inputs(); before = deepcopy(data)
    out = entry.apply_profile_entry(data, payload, **kw)
    assert out["preset"]["ramp_feedrate_mm_min"] == 175 and data == before
    assert out["ramp_feed"]["status"] == "preserved"
    assert not out["ramp_feed"]["slotting_reference_validated"]


@pytest.mark.parametrize("load", [{}, {"status":"budget_infeasible","force_budget_n":100},
    *({"status":"applied","force_budget_n":value} for value in (None,0,-1,True,math.nan,math.inf))])
def test_missing_or_invalid_parent_budget_preserves_source_without_local_budget(load, modeled_reference):
    data,payload,kw=inputs();payload["load_diagnostics"]=load
    out=entry.apply_profile_entry(data,payload,**kw)
    assert out["preset"]["ramp_feedrate_mm_min"] == 175
    assert out["ramp_feed"]["reason"] == "missing_or_invalid_operation_force_budget"
    assert not modeled_reference


def test_native_transport_failure_never_falls_back(monkeypatch, modeled_reference):
    def broken(*args, **kwargs):raise NativeBackendError("stale binary")
    monkeypatch.setattr(entry, "calculate_profiled", broken)
    data, payload, kw = inputs()
    with pytest.raises(NativeBackendError, match="stale binary"):
        entry.apply_profile_entry(data, payload, **kw)


def test_pitch_outside_tool_reach_is_preserved_not_reduced(monkeypatch, modeled_reference):
    def no_reach(*args, **kwargs):raise ValueError("fixed doc_mm is outside its resolved bounds")
    monkeypatch.setattr(entry, "calculate_profiled", no_reach)
    data, payload, kw = inputs()
    data["operation_context"]["ramp"].update(min_center_diameter_mm=200, max_center_diameter_mm=200, max_stepdown_mm=None)
    out = entry.apply_profile_entry(data, payload, **kw)
    assert out["ramp_feed"]["reason"] == "infeasible_configured_entry_reference"
    assert out["preset"]["ramp_feedrate_mm_min"] == 175
    assert data["operation_context"]["ramp"]["angle_deg"] == 2


@pytest.mark.parametrize("ramp", [dict(enabled=False), dict(type="noRamp"), {}])
def test_declared_clear_finishing_plunge_follows_cutting_with_machine_cap(ramp, modeled_reference):
    data, payload, kw = inputs(); data["operation_context"]["ramp"] = ramp
    kw["profile"]["entry_policy"]["plunge_assumes_clearance"] = True
    payload["preset"]["cutting_feedrate_mm_min"] = kw["machine"].max_feed_mm_min*2
    out = entry.apply_profile_entry(data, payload, **kw)
    assert out["preset"]["plunge_feedrate_mm_min"] == kw["machine"].max_feed_mm_min
    assert out["plunge_policy"]["source"] == "profile_clearance_assumption"
    assert out["plunge_policy"]["machine_feed_capped"]
    assert out["plunge_policy"]["entry_load_validated"] is False


@pytest.mark.parametrize("ramp", [dict(enabled=True), dict(type="helix"), dict(type="plunge")])
def test_clearance_assumption_never_overrides_active_or_unknown_entry(ramp, modeled_reference):
    data, payload, kw = inputs(); data["operation_context"]["ramp"] = ramp
    kw["profile"]["entry_policy"]["plunge_assumes_clearance"] = True
    out = entry.apply_profile_entry(data, payload, **kw)
    assert out["preset"]["plunge_feedrate_mm_min"] == 150
    assert out["plunge_policy"]["reason"] == "active_or_unknown_entry_preserves_axial_feed"


def test_valid_explicit_plunge_wins_without_changing_ramp(modeled_reference):
    data, payload, kw = inputs(); automatic = entry.apply_profile_entry(data, deepcopy(payload), **kw)
    data["plunge_feed_mm_min"] = 250
    selected = entry.apply_profile_entry(data, payload, **kw)
    assert selected["preset"]["plunge_feedrate_mm_min"] == 250
    assert selected["ramp_feed"] == automatic["ramp_feed"]
    assert selected["plunge_policy"]["source"] == "user_override"


@pytest.mark.parametrize("feed", [True, 0, -1, float("nan"), float("inf"), 1e9])
def test_invalid_explicit_plunge_is_rejected(feed, modeled_reference):
    data, payload, kw = inputs(); data["plunge_feed_mm_min"] = feed
    with pytest.raises(ValueError, match="Plunge feed"):
        entry.apply_profile_entry(data, payload, **kw)


@pytest.mark.parametrize("process", ["drilling", "tapping", "thread_milling", "reaming", "source_data"])
def test_specialized_process_plunge_and_ramp_remain_owned_by_specialist(process, modeled_reference):
    data, payload, kw = inputs(); data["plunge_feed_mm_min"] = 250
    kw["profile"]["process"] = process
    before = deepcopy(payload["preset"])
    out = entry.apply_profile_entry(data, payload, **kw)
    assert out["preset"] == before and not modeled_reference
    assert out["plunge_policy"]["reason"] == "specialized_process_plunge_preserved"


@pytest.mark.parametrize("changes", [dict(strategy="drill"), dict(strategy="thread"),
    dict(capabilities={"synchronized":True}), dict(capabilities={"css":True})])
def test_milling_profile_cannot_override_specialized_operation_semantics(changes, modeled_reference):
    data, payload, kw = inputs(); data.update(changes); data["plunge_feed_mm_min"] = 250
    before = deepcopy(payload["preset"])
    assert entry.apply_profile_entry(data, payload, **kw)["preset"] == before
    assert not modeled_reference


@pytest.mark.parametrize("percent,operation", [(0,"adaptive2d"), (100,"adaptive2d"), (100,"pocket2d")])
def test_actual_native_entry_reference_respects_load_and_fixed_geometry(percent, operation, monkeypatch):
    binary = Path(__file__).resolve().parents[1]/"target/release/chipwise-feeds-native"
    monkeypatch.delenv("FUSION_CAM_FEEDS_BACKEND", raising=False)
    monkeypatch.setenv("FUSION_CAM_FEEDS_NATIVE", str(binary))
    from mymill_feeds import ramp_feed as compatibility
    def no_python_fallback(**kwargs):raise AssertionError("Python ramp math called")
    monkeypatch.setattr(compatibility, "adaptive_ramp_feed", no_python_fallback)
    data, payload, kw = inputs(); data["strategy"] = operation
    payload["load_diagnostics"]["cut_load_percent"] = percent
    out = entry.apply_profile_entry(data, payload, **kw); ramp = out["ramp_feed"]
    if percent == 100:
        assert ramp["status"] == "estimated"
    if ramp["status"] == "estimated":
        model = ramp["slotting_reference_load_model"]; load = ramp["slotting_reference_load_diagnostics"]
        assert model["valid"] and model["rpm"] == pytest.approx(4000)
        assert model["doc_mm"] == pytest.approx(ramp["pitch_ceiling_mm_per_orbit"])
        assert model["woc_mm"] == 6.35 and model["radial_chip_thinning_factor"] == 1
        assert load["cut_load_percent"] == percent
        assert load["budget_basis"] == "shared_operation_force_budget"
        assert load["force_budget_n"] == 100.
        assert load["budget_fraction"] is None
        assert load["selected_force_n"] <= load["force_budget_n"]*(1+1e-7)
        assert out["preset"]["ramp_feedrate_mm_min"] <= kw["machine"].max_feed_mm_min
    else:
        assert out["preset"]["ramp_feedrate_mm_min"] == 175
        assert ramp["slotting_reference_load_diagnostics"]["status"] == "budget_infeasible"
