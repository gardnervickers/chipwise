"""Typed Python interface to the Rust feeds calculator."""
from __future__ import annotations

from dataclasses import dataclass

from .models import (CutResult, MachineProfile, MaterialProfile, Range, RecommendationRequest,
                     StrategyProfile, ToolProfile)
from .native_backend import native


@dataclass(frozen=True)
class DefaultResolution:
    label: str
    base_range: Range
    final_range: Range
    material_name: str
    tool_material: str
    family_scale: float
    tool_scale: float
    strategy_scale: float
    exact_override: Range | None
    input_source: str = "profile"
    # Where a tabulated default comes from, shown with results that use it.
    note: str | None = None

    @property
    def summary(self) -> str:
        if self.input_source == "explicit":
            return "explicit cutting data"
        parts = [f"material {self.material_name}/{self.tool_material}"]
        if self.input_source == "drill_feed_table":
            parts = [f"drill feed table {self.material_name}/{self.tool_material}"]
        if self.exact_override is not None:
            parts.append("exact tool override")
        else:
            if self.family_scale != 1.0:
                parts.append(f"family x{self.family_scale:.2f}")
            if self.tool_scale != 1.0:
                parts.append(f"tool x{self.tool_scale:.2f}")
        if self.strategy_scale != 1.0:
            parts.append(f"strategy x{self.strategy_scale:.2f}")
        return " -> ".join(parts)


@dataclass(frozen=True)
class CalculationOutcome:
    result: CutResult | None
    error: str | None
    defaults: dict[str, DefaultResolution]
    request: RecommendationRequest
    best_attempt: CutResult | None = None
    warnings: tuple[str, ...] = ()


@native
def resolve_defaults(
    machine: MachineProfile,
    tool: ToolProfile,
    material: MaterialProfile,
    strategy: StrategyProfile,
    *,
    surface_speed: Range | None = None,
    chipload: Range | None = None,
) -> dict[str, DefaultResolution]:
    ...


@native
def calculate(
    machine: MachineProfile,
    tool: ToolProfile,
    material: MaterialProfile,
    strategy: StrategyProfile,
    *,
    doc_mm: Range,
    woc_mm: Range,
    surface_speed: Range | None = None,
    chipload: Range | None = None,
    max_deflection_mm: float | None = None,
    rpm_cap: float | None = None,
    seed: int = 0,
    restarts: int = 48,
    radial_chip_thinning: bool | None = None,
    workholding_mode: str = "normal",
    max_cusp_height_mm: float | None = None,
    min_relative_tool_life: float | None = None,
    deflection_policy: str | None = None,
    max_bending_stress_mpa: float | None = None,
    pilot_diameter_mm: float | None = None,
) -> CalculationOutcome:
    ...


@native
def drill_pilot_advice(request: RecommendationRequest, best: CutResult | None) -> str:
    ...


@native
def resolve_surface_speed(
    machine: MachineProfile,
    tool: ToolProfile,
    material: MaterialProfile,
    strategy: StrategyProfile,
    defaults: dict[str, DefaultResolution],
    *,
    surface_speed: Range | None = None,
) -> tuple[Range, list[str]]:
    ...


@native
def machine_limited_surface_speed(profile_range: Range, tool: ToolProfile, machine: MachineProfile) -> Range | None:
    ...


@native
def slowed_surface_speed(profile_range: Range, tool: ToolProfile, machine: MachineProfile) -> Range | None:
    ...


@native
def slowed_speed_warning(slowed: Range, tool: ToolProfile, machine: MachineProfile) -> str:
    ...
