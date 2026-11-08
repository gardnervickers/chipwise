"""Real native profile boundary: no Python cutting-math substitute."""
from dataclasses import asdict, replace
import json
import math
from pathlib import Path

import pytest

from mymill_feeds.cut_profiles import (
    ProfiledOutcome, calculate_profiled, cut_profile_catalog, resolve_cut_profile,
)
from mymill_feeds.models import MachineProfile, MaterialProfile, Range, ToolProfile
from mymill_feeds.native_backend import NativeBackendError, _decode
from mymill_feeds.profiles import load_strategy_profile

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target/release/chipwise-feeds-native"


@pytest.fixture
def native_profiles(monkeypatch):
    assert BINARY.is_file(), "Build the configured native calculator before profile checks"
    monkeypatch.setenv("FUSION_CAM_FEEDS_NATIVE", str(BINARY))
    monkeypatch.delenv("FUSION_CAM_FEEDS_NATIVE_SHA256", raising=False)
    # The new facade is native-only even when legacy standalone APIs select Python.
    monkeypatch.setenv("FUSION_CAM_FEEDS_BACKEND", "python")
    raw = json.loads((ROOT / "tests/fixtures/rust-feeds/calculator.json").read_text())["cases"][0]["input"]["profiles"]
    return tuple(_decode(model, raw[key]) for model, key in (
        (MachineProfile, "machine"), (ToolProfile, "tool"), (MaterialProfile, "material"),
    ))


def test_catalogue_and_resolution_unwrap_native_envelope(native_profiles):
    expected = json.loads((ROOT / "crates/chipwise-feeds/src/tables/cut_profiles.json").read_text())
    assert cut_profile_catalog() == expected
    resolved = resolve_cut_profile("contour2d", "flat_endmill", "slotting")
    assert resolved["resolved"] == "slotting"
    assert resolved["suggested"] == "wall_finishing"
    assert resolved["source"] == "user"
    assert resolved["profile"]["strategy_profile"] == "slotting"
    assert not resolved["stock_inferred"]
    assert resolve_cut_profile("unknown", "flat_endmill")["resolved"] == "source_data"
    with pytest.raises(ValueError, match="does not support"):
        resolve_cut_profile("contour2d", "ball_endmill", "slotting")


@pytest.mark.parametrize("load,fraction", [(0, .35), (50, .75), (100, 1)])
def test_real_profile_transport_restores_compatible_outcome_dataclasses(native_profiles, load, fraction):
    out = calculate_profiled(*native_profiles, load_strategy_profile("adaptive_roughing"),
                             operation="adaptive2d", cut_load_percent=load, restarts=4)
    assert isinstance(out, ProfiledOutcome)
    assert out.error is None
    assert out.result.valid
    assert isinstance(out.request.constraints.doc_mm, Range)
    assert isinstance(out.defaults["chipload"].final_range, Range)
    assert out.profile_resolution["resolved"] == "roughing"
    assert out.load_diagnostics["budget_fraction"] == pytest.approx(fraction)
    assert out.load_diagnostics["force_budget_n"] == pytest.approx(
        out.load_diagnostics["reference_force_n"] * fraction)
    assert out.result.cutting_force_n <= out.load_diagnostics["force_budget_n"] * (1 + 1e-9)
    assert out.result.chipload_mm >= out.request.constraints.chipload_mm.minimum
    assert out.result.surface_speed_m_min >= out.request.constraints.surface_speed_m_min.minimum
    json.dumps(asdict(out), allow_nan=False)


def test_fixed_assumed_geometry_and_native_errors_cross_facade(native_profiles):
    out = calculate_profiled(*native_profiles, load_strategy_profile("profile_finishing"),
                             operation="contour2d", optimize_woc=False, cut_load_percent=100, restarts=4)
    assert out.error is None
    assert out.resolved_bounds["woc_role"] == "assumed_fixed"
    assert out.request.constraints.woc_mm.is_fixed
    assert out.result.woc_mm == pytest.approx(native_profiles[1].diameter_mm * .04)
    with pytest.raises(ValueError, match="unknown cutting profile"):
        calculate_profiled(*native_profiles, load_strategy_profile("standard"),
                           operation="face", cutting_profile="nonexistent")
    with pytest.raises(ValueError, match="specialized"):
        calculate_profiled(*native_profiles, load_strategy_profile("standard"),
                           operation="unknown", cutting_profile="source_data")


def test_profile_facade_requires_native_even_for_legacy_python_backend(monkeypatch):
    monkeypatch.setenv("FUSION_CAM_FEEDS_BACKEND", "python")
    monkeypatch.delenv("FUSION_CAM_FEEDS_NATIVE", raising=False)
    with pytest.raises(NativeBackendError, match="not configured"):
        cut_profile_catalog()
    with pytest.raises(NativeBackendError, match="not configured"):
        resolve_cut_profile("face", "flat_endmill")


def test_indexable_face_auto_speed_uses_native_process_data(native_profiles):
    machine,tool,material=native_profiles
    tool=replace(tool,family="face_mill",diameter_mm=50,flutes=4)
    limits={"chipload_mm":{"minimum":.1,"maximum":.125},"max_axial_doc_mm":2,
            "source":"declared insert data","basis":"user_assumption"}
    arguments=dict(operation="face",cut_load_percent=100,max_doc_mm=2,facing_limits=limits,restarts=4)
    automatic=calculate_profiled(machine,tool,material,load_strategy_profile("facing"),**arguments)
    assert automatic.error is None
    assert automatic.result.valid
    assert automatic.resolved_bounds["speed_resolution"]["source"] == "generic_facing"
    assert automatic.defaults["surface_speed"].input_source == "generic_facing"
    assert automatic.request.constraints.chipload_mm == Range(.1,.125)
    explicit=calculate_profiled(machine,tool,material,load_strategy_profile("facing"),
                                surface_speed=Range.fixed(60),**arguments)
    assert explicit.error is None
    assert explicit.request.constraints.surface_speed_m_min == Range.fixed(60)
    assert explicit.resolved_bounds["speed_resolution"] is None


def test_exact_native_depth_boundary_does_not_create_an_extra_depth_level(native_profiles):
    machine,tool,material=native_profiles
    machine=replace(machine,min_rpm=300,max_rpm=4250,peak_torque_rpm=3500)
    tool=replace(tool,family="face_mill",diameter_mm=50,flutes=4,stickout_mm=48,
                 flute_length_mm=12,helix_angle_deg=14,corner_radius_mm=.7874)
    limits={"chipload_mm":{"minimum":.1,"maximum":.125},"max_axial_doc_mm":2,
            "source":"declared insert data","basis":"user_assumption"}
    out=calculate_profiled(machine,tool,material,load_strategy_profile("facing"),
                           operation="face",cut_load_percent=50,max_doc_mm=2,facing_limits=limits)
    assert out.error is None
    assert out.result.doc_mm == 2
    assert math.ceil(2.00000000000005 / out.result.doc_mm - 1e-8) == 1
    assert out.result.cutting_force_n <= out.load_diagnostics["force_budget_n"]
    diagnostics=out.result.recommendation_diagnostics
    assert diagnostics["maximum_depth_candidate"]["status"] == "feasible"
    assert "doc_mm" in diagnostics["optimized_variables"]
    assert not diagnostics["limits"]["doc_mm"]["fixed"]
