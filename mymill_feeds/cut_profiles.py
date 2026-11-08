"""Native-owned cutting profiles and load budgets.

These calls are for headless calculator workers. They require a configured,
source-compatible native backend and never fall back to Python cutting math.
The catalogue may be fetched once by a worker and sent to the Fusion UI.
"""
from __future__ import annotations

from dataclasses import dataclass
from typing import Any

from .calculator import CalculationOutcome
from .models import MachineProfile, MaterialProfile, Range, StrategyProfile, ToolProfile
from .native_backend import _decode, _plain, _profiles, _raise, dispatch


@dataclass(frozen=True)
class ProfiledOutcome(CalculationOutcome):
    profile_resolution: dict[str, Any] | None = None
    resolved_bounds: dict[str, Any] | None = None
    load_diagnostics: dict[str, Any] | None = None


def cut_profile_catalog() -> dict[str, Any]:
    return _call("cut_profile_catalog", {})


def _call(method: str, value: dict[str, Any]) -> dict[str, Any]:
    answer = dispatch(method, value)
    if not answer["ok"]:
        _raise(answer["error"])
    return answer["result"]


def resolve_cut_profile(
    operation: str, cutter_family: str, requested: str = "auto",
) -> dict[str, Any]:
    return _call("resolve_cut_profile", {
        "operation": operation, "cutter_family": cutter_family, "requested": requested,
    })


def calculate_profiled(
    machine: MachineProfile,
    tool: ToolProfile,
    material: MaterialProfile,
    strategy: StrategyProfile,
    *,
    operation: str,
    cutting_profile: str = "auto",
    cut_load_percent: float = 50,
    shared_force_budget_n: float | None = None,
    optimize_doc: bool = True,
    optimize_woc: bool = True,
    min_doc_mm: float | None = None,
    max_doc_mm: float | None = None,
    max_woc_mm: float | None = None,
    fixed_doc_mm: float | None = None,
    fixed_woc_mm: float | None = None,
    surface_speed: Range | None = None,
    chipload: Range | None = None,
    rpm_cap: float | None = None,
    radial_chip_thinning: bool | None = None,
    max_deflection_mm: float | None = None,
    max_cusp_height_mm: float | None = None,
    min_relative_tool_life: float | None = None,
    max_bending_stress_mpa: float | None = None,
    facing_limits: dict[str, Any] | None = None,
    pilot_diameter_mm: float | None = None,
    seed: int = 0,
    restarts: int = 16,
) -> ProfiledOutcome:
    values = dict(locals())
    profiles = _profiles(values)
    return _decode(ProfiledOutcome, _call("calculate_profiled", {
        "profiles": profiles, "options": {key: _plain(value) for key, value in values.items()},
    }))
