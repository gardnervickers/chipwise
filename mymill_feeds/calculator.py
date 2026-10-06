from __future__ import annotations

from dataclasses import dataclass, replace

from .engine import NoValidCutError, recommend_cut
from .models import (
    CutConstraints,
    CutResult,
    MachineProfile,
    MaterialProfile,
    Range,
    RecommendationRequest,
    StrategyProfile,
    ToolMaterialAdjustment,
    ToolProfile,
)
from .profiles import default_constraints, load_tool_family_profile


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

    @property
    def summary(self) -> str:
        if self.input_source == "explicit":
            return "explicit cutting data"
        parts = [f"material {self.material_name}/{self.tool_material}"]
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


def resolve_defaults(
    machine: MachineProfile,
    tool: ToolProfile,
    material: MaterialProfile,
    strategy: StrategyProfile,
    *,
    surface_speed: Range | None = None,
    chipload: Range | None = None,
) -> dict[str, DefaultResolution]:
    if tool.family == "face_mill":
        override = tool.material_overrides.get(material.name.lower())
        result = {}
        for key, label, explicit, stored, scale in (
            ("surface_speed", "Surface Speed", surface_speed,
             override.surface_speed_m_min if override else None, strategy.surface_speed_scale),
            ("chipload", "Chipload", chipload,
             override.chipload_mm if override else None, strategy.chipload_scale),
        ):
            value = explicit if explicit is not None else stored
            if value is None:
                raise ValueError(
                    f"face mill requires explicit {key} or a tool-specific material override; "
                    "generic end-mill defaults are not applicable"
                )
            result[key] = DefaultResolution(
                label=label, base_range=value,
                final_range=value if explicit is not None else _scale_range(value, scale),
                material_name=material.name, tool_material=tool.tool_material,
                family_scale=1.0, tool_scale=1.0,
                strategy_scale=1.0 if explicit is not None else scale,
                exact_override=stored, input_source="explicit" if explicit is not None else "profile",
            )
        return result
    family = load_tool_family_profile(tool.family)
    family_adjustment = family.material_adjustments.get(material.name.lower(), ToolMaterialAdjustment())
    tool_adjustment = tool.material_adjustments.get(material.name.lower(), ToolMaterialAdjustment())
    tooling = material.tooling[tool.tool_material.lower()]
    surface_override = tool.material_overrides.get(material.name.lower())

    surface_base = Range(
        minimum=tooling.surface_speed_m_min.minimum,
        maximum=max(tooling.surface_speed_m_min.minimum, tooling.surface_speed_m_min.maximum * machine.surface_speed_scale),
    )
    chipload_base = Range(
        minimum=tooling.chipload_ratio.minimum * tool.diameter_mm,
        maximum=max(
            tooling.chipload_ratio.minimum * tool.diameter_mm,
            tooling.chipload_ratio.maximum * tool.diameter_mm * machine.chipload_scale,
        ),
    )

    surface_exact = surface_override.surface_speed_m_min if surface_override else None
    chipload_exact = surface_override.chipload_mm if surface_override else None
    surface_pre_strategy = surface_exact or _scale_range(
        surface_base,
        family_adjustment.surface_speed_scale * tool_adjustment.surface_speed_scale,
    )
    chipload_pre_strategy = chipload_exact or _scale_range(
        chipload_base,
        family_adjustment.chipload_scale * tool_adjustment.chipload_scale,
    )

    return {
        "surface_speed": DefaultResolution(
            label="Surface Speed",
            base_range=surface_base,
            final_range=_scale_range(surface_pre_strategy, strategy.surface_speed_scale),
            material_name=material.name,
            tool_material=tool.tool_material,
            family_scale=family_adjustment.surface_speed_scale,
            tool_scale=tool_adjustment.surface_speed_scale,
            strategy_scale=strategy.surface_speed_scale,
            exact_override=surface_exact,
        ),
        "chipload": DefaultResolution(
            label="Chipload",
            base_range=chipload_base,
            final_range=_scale_range(chipload_pre_strategy, strategy.chipload_scale),
            material_name=material.name,
            tool_material=tool.tool_material,
            family_scale=family_adjustment.chipload_scale,
            tool_scale=tool_adjustment.chipload_scale,
            strategy_scale=strategy.chipload_scale,
            exact_override=chipload_exact,
        ),
    }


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
) -> CalculationOutcome:
    if rpm_cap is not None:
        machine = replace(machine, max_rpm=min(machine.max_rpm, rpm_cap))
    defaults = resolve_defaults(machine, tool, material, strategy, surface_speed=surface_speed, chipload=chipload)
    resolved_surface = surface_speed or defaults["surface_speed"].final_range
    resolved_chipload = chipload or defaults["chipload"].final_range
    constraints = CutConstraints(
        doc_mm=doc_mm,
        woc_mm=woc_mm,
        surface_speed_m_min=resolved_surface,
        chipload_mm=resolved_chipload,
        adaptive=strategy.adaptive,
        plunge_rate_scale=strategy.plunge_rate_scale,
        max_deflection_mm=tool.max_deflection_mm if max_deflection_mm is None else max_deflection_mm,
        radial_chip_thinning=radial_chip_thinning,
    )
    request = RecommendationRequest(
        machine=machine,
        tool=tool,
        material=material,
        constraints=constraints,
        strategy=strategy,
        seed=seed,
        restarts=restarts,
        workholding_mode=workholding_mode,
    )
    try:
        result = recommend_cut(request)
        return CalculationOutcome(result=result, error=None, defaults=defaults, request=request)
    except NoValidCutError as exc:
        return CalculationOutcome(
            result=None,
            error=str(exc),
            defaults=defaults,
            request=request,
            best_attempt=exc.best_attempt,
        )


def _scale_range(value_range: Range, scale: float) -> Range:
    return Range(value_range.minimum * scale, value_range.maximum * scale)
