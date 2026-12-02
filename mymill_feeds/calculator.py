from __future__ import annotations

import math
from dataclasses import dataclass, replace

from .cutting_speed import DrillBelowSpindleMinimum, resolve_automatic_surface_speed
from .drill_feeds import (
    MIN_DRILL_CHIP_PER_LIP_MM, MissingDrillFeed, drill_feed_floor, generic_drill_feed, slowed_feed_reason,
)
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
from .profiles import builtin_override_notes, load_tool_family_profile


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
    try:
        tooling = material.tooling[tool.tool_material.lower()]
    except KeyError as exc:
        raise ValueError(
            f"no {tool.tool_material} cutting data for {material.name}; supply explicit surface speed and chipload"
        ) from exc
    surface_override = tool.material_overrides.get(material.name.lower())

    surface_base = Range(
        minimum=tooling.surface_speed_m_min.minimum,
        maximum=max(tooling.surface_speed_m_min.minimum, tooling.surface_speed_m_min.maximum * machine.surface_speed_scale),
    )
    # Material chipload ratios are per cutting edge. Drills use feed per
    # revolution, so multiply by the number of lips (flutes). Twist drills take
    # their feed from the drill feed table when it has the material.
    edges = max(tool.flutes, 1) if family.geometry == "drill" else 1
    chipload_base = Range(
        minimum=tooling.chipload_ratio.minimum * tool.diameter_mm * edges,
        maximum=max(
            tooling.chipload_ratio.minimum * tool.diameter_mm * edges,
            tooling.chipload_ratio.maximum * tool.diameter_mm * machine.chipload_scale * edges,
        ),
    )
    chipload_source, chipload_note = "profile", None
    if tool.family == "drill":
        try:
            drill_feed = generic_drill_feed(tool, material.name)
        except MissingDrillFeed:
            drill_feed = None
        if drill_feed is not None:
            feed = drill_feed.feed_per_rev_mm
            chipload_base = Range(feed.minimum, max(feed.minimum, feed.maximum * machine.chipload_scale))
            chipload_source, chipload_note = "drill_feed_table", f"Drill feed from {drill_feed.text()}."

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
            label="Feed per Revolution" if family.geometry == "drill" else "Chipload",
            base_range=chipload_base,
            final_range=_scale_range(chipload_pre_strategy, strategy.chipload_scale),
            material_name=material.name,
            tool_material=tool.tool_material,
            family_scale=family_adjustment.chipload_scale,
            tool_scale=tool_adjustment.chipload_scale,
            strategy_scale=strategy.chipload_scale,
            exact_override=chipload_exact,
            input_source=chipload_source if chipload_exact is None else "profile",
            note=chipload_note if chipload_exact is None else None,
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
    max_cusp_height_mm: float | None = None,
    min_relative_tool_life: float | None = None,
    deflection_policy: str | None = None,
    max_bending_stress_mpa: float | None = None,
    pilot_diameter_mm: float | None = None,
) -> CalculationOutcome:
    if rpm_cap is not None:
        machine = replace(machine, max_rpm=min(machine.max_rpm, rpm_cap))
    defaults = resolve_defaults(machine, tool, material, strategy, surface_speed=surface_speed, chipload=chipload)
    speed_error = None
    try:
        resolved_surface, speed_warnings = resolve_surface_speed(
            machine, tool, material, strategy, defaults, surface_speed=surface_speed,
        )
    except DrillBelowSpindleMinimum as exc:
        # Reported as a failed outcome; the range only fills in the request.
        speed_error = str(exc)
        resolved_surface = Range.fixed(math.pi * tool.diameter_mm * machine.min_rpm / 1000.0)
        speed_warnings = []
    speed_warnings.extend(builtin_override_notes(material=material, strategy=strategy, tool_family=tool.family))
    resolved_chipload = chipload or defaults["chipload"].final_range
    drill_feed_low = None
    if tool.family in {"drill", "spot_drill"}:
        from .holemaking import deep_hole_derating
        derating = deep_hole_derating(doc_mm.maximum, tool.diameter_mm)
        if derating.surface_speed_scale < 1.0 or derating.feed_scale < 1.0:
            # Explicit inputs are the caller's own data and are not derated.
            if surface_speed is None:
                resolved_surface = _scale_range(resolved_surface, derating.surface_speed_scale)
            if chipload is None:
                resolved_chipload = _scale_range(resolved_chipload, derating.feed_scale)
            speed_warnings.append(
                f"Hole depth {derating.depth_to_diameter:.1f}xD: speed x{derating.surface_speed_scale:.2f}, "
                f"feed x{derating.feed_scale:.2f} (deep-hole table; explicit inputs are not derated). "
                "Use a peck cycle and clear chips."
                + (" Depth exceeds the 6xD table; consider a parabolic or long-series drill."
                   if derating.beyond_table else "")
            )
        if pilot_diameter_mm is not None and tool.family == "drill" and 0 < pilot_diameter_mm < tool.diameter_mm:
            ring = 1.0 - (pilot_diameter_mm / tool.diameter_mm) ** 2
            speed_warnings.append(
                f"Drill opens a {pilot_diameter_mm:g} mm pilot hole: torque and thrust are for the ring outside it, "
                f"{ring:.0%} of the solid hole's torque at the same feed."
            )
        if chipload is None:
            if defaults["chipload"].note:
                speed_warnings.append(defaults["chipload"].note)
            # A drill that is heavy for the spindle slows its feed, down to a
            # chip of MIN_DRILL_CHIP_PER_LIP_MM per lip, before it fails.
            drill_feed_low = resolved_chipload.minimum
            resolved_chipload = Range(min(drill_feed_low, drill_feed_floor(tool)), resolved_chipload.maximum)
    constraints = CutConstraints(
        doc_mm=doc_mm,
        woc_mm=woc_mm,
        surface_speed_m_min=resolved_surface,
        chipload_mm=resolved_chipload,
        adaptive=strategy.adaptive,
        plunge_rate_scale=strategy.plunge_rate_scale,
        max_deflection_mm=(tool.max_deflection_mm * strategy.resolved_deflection_scale
                           if max_deflection_mm is None else max_deflection_mm),
        # None takes the strategy's default: on for adaptive and finishing.
        radial_chip_thinning=(strategy.resolved_radial_chip_thinning
                              if radial_chip_thinning is None else radial_chip_thinning),
        max_cusp_height_mm=max_cusp_height_mm,
        min_relative_tool_life=min_relative_tool_life,
        deflection_policy=deflection_policy or strategy.resolved_deflection_policy,
        max_bending_stress_mpa=max_bending_stress_mpa,
        pilot_diameter_mm=pilot_diameter_mm,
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
    if speed_error is not None:
        return CalculationOutcome(result=None, error=speed_error, defaults=defaults, request=request,
                                  warnings=tuple(speed_warnings))
    try:
        result = recommend_cut(request)
        if drill_feed_low is not None and result.chipload_mm < drill_feed_low * (1 - 1e-9):
            speed_warnings.append(
                f"Drill feed {result.chipload_mm:.3f} mm/rev is below the {drill_feed_low:.3f} mm/rev its feed data starts at, "
                f"{slowed_feed_reason(result)}. Each lip still takes at least a {MIN_DRILL_CHIP_PER_LIP_MM:g} mm chip."
            )
        return CalculationOutcome(result=result, error=None, defaults=defaults, request=request,
                                  warnings=tuple(speed_warnings) + tuple(result.warnings))
    except NoValidCutError as exc:
        failure = CalculationOutcome(
            result=None,
            error=str(exc) + drill_pilot_advice(request, exc.best_attempt),
            defaults=defaults,
            request=request,
            best_attempt=exc.best_attempt,
            warnings=tuple(speed_warnings),
        )
    slowed = (None if surface_speed is not None or tool.family in {"drill", "spot_drill"}
              else slowed_surface_speed(defaults["surface_speed"].final_range, tool, machine))
    if slowed is None:
        return failure
    slow_request = replace(request, constraints=replace(constraints, surface_speed_m_min=slowed))
    try:
        result = recommend_cut(slow_request)
    except NoValidCutError:
        return failure
    return CalculationOutcome(result=result, error=None, defaults=defaults, request=slow_request,
                              warnings=tuple(speed_warnings) + (slowed_speed_warning(slowed, tool, machine),)
                              + tuple(result.warnings))


def drill_pilot_advice(request: RecommendationRequest, best: CutResult | None) -> str:
    """For a twist drill short of spindle torque, the pilot or steps that would fit."""
    if request.tool.family != "drill" or best is None or "torque_max" not in best.violations:
        return ""
    from .holemaking import pilot_plan
    plan = pilot_plan(request.machine, diameter_mm=request.tool.diameter_mm, torque_nm=best.torque_nm, rpm=best.rpm,
                      pilot_diameter_mm=request.constraints.pilot_diameter_mm)
    if plan is None:
        return ". Stepping the hole up would take more than four drills: mill it or use a smaller drill."
    return f". To drill it: {plan.text()}, or use a smaller drill."


def resolve_surface_speed(
    machine: MachineProfile,
    tool: ToolProfile,
    material: MaterialProfile,
    strategy: StrategyProfile,
    defaults: dict[str, DefaultResolution],
    *,
    surface_speed: Range | None = None,
) -> tuple[Range, list[str]]:
    """Choose the cutting-speed bounds the optimizer may use.

    Explicit bounds are used unchanged. Drills use the drilling speed table
    (not milling speeds). Profile milling ranges that a slow spindle cannot
    reach are lowered to the reachable maximum: running a cutter below its
    catalog speed at full chipload is normal practice on low-RPM machines,
    whereas refusing to calculate is not useful. If no cut fits there,
    calculate() retries with slowed_surface_speed().
    """
    if surface_speed is not None:
        return surface_speed, []
    warnings: list[str] = []
    if tool.family in {"drill", "spot_drill"}:
        try:
            resolution = resolve_automatic_surface_speed(machine, tool, material, strategy)
            return resolution.surface_speed_m_min, list(resolution.warnings)
        except DrillBelowSpindleMinimum:
            raise
        except ValueError as exc:
            warnings.append(f"Drilling speed table unavailable ({exc}); using the milling profile range.")
    profile_range = defaults["surface_speed"].final_range
    limited = machine_limited_surface_speed(profile_range, tool, machine)
    if limited is None:
        return profile_range, warnings
    if limited.maximum < profile_range.minimum:
        note = (
            f"Spindle maximum {machine.max_rpm:.0f} rpm limits cutting speed to {limited.maximum:.1f} m/min, "
            f"below the profile minimum of {profile_range.minimum:.1f} m/min."
        )
    else:
        note = (
            f"Spindle maximum {machine.max_rpm:.0f} rpm lowers the profile's upper cutting speed bound "
            f"from {profile_range.maximum:.1f} to {limited.maximum:.1f} m/min."
        )
    return limited, warnings + [note]


def machine_limited_surface_speed(profile_range: Range, tool: ToolProfile, machine: MachineProfile) -> Range | None:
    """Return a range capped at the spindle's reachable speed, or None if the profile range fits."""
    max_reachable = math.pi * tool.diameter_mm * machine.max_rpm / 1000.0
    if max_reachable >= profile_range.maximum:
        return None
    return Range(
        minimum=min(profile_range.minimum, max_reachable),
        maximum=max(0.001, max_reachable),
    )


def slowed_surface_speed(profile_range: Range, tool: ToolProfile, machine: MachineProfile) -> Range | None:
    """A wider speed range to retry with when no cut fits the machine-limited one.

    When the catalog range is above the spindle's reach, the machine-limited
    range is pinned at (or just under) the top RPM. In a constant-power band
    the spindle has more torque as it slows, down to its peak-torque RPM, so a
    torque- or power-bound cut that fails at the top RPM can still fit a
    little slower. Slowing below the peak-torque RPM gains no torque, and a
    spindle without a constant-power band gains nothing, so those get None.
    Callers use this only after the limited range has failed, which keeps
    every cut that already solves unchanged.
    """
    limited = machine_limited_surface_speed(profile_range, tool, machine)
    if limited is None:
        return None
    floor_rpm = max(machine.min_rpm, _peak_torque_rpm(machine))
    if floor_rpm >= machine.max_rpm:
        return None
    floor = math.pi * tool.diameter_mm * floor_rpm / 1000.0
    if floor >= limited.minimum:
        return None
    return Range(minimum=floor, maximum=limited.maximum)


def slowed_speed_warning(slowed: Range, tool: ToolProfile, machine: MachineProfile) -> str:
    floor_rpm = slowed.minimum * 1000.0 / (math.pi * tool.diameter_mm)
    return (
        f"No cut fits in the spindle-limited speed range (up to {machine.max_rpm:.0f} rpm). "
        f"The speed may drop to {floor_rpm:.0f} rpm ({slowed.minimum:.0f} m/min), "
        "where the spindle has more torque."
    )


def _peak_torque_rpm(machine: MachineProfile) -> float:
    """The RPM below which slowing down adds no torque (the lowest range's, with belt ranges)."""
    if machine.speed_ranges:
        return min(spindle_range.peak_torque_rpm for spindle_range in machine.speed_ranges)
    return machine.peak_torque_rpm


def _scale_range(value_range: Range, scale: float) -> Range:
    return Range(value_range.minimum * scale, value_range.maximum * scale)
