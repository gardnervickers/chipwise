"""Automatic-speed bounds with generic defaults and optional sourced overrides."""
from dataclasses import asdict, dataclass
import math
from functools import lru_cache
from importlib import resources

import yaml

from .models import MachineProfile, MaterialProfile, Range, StrategyProfile, ToolProfile


class MissingDrillingSpeed(ValueError):
    """The drilling speed table has no row for this material and drill material."""


class DrillBelowSpindleMinimum(ValueError):
    """The drill should turn slower than the spindle's minimum RPM allows."""


@dataclass(frozen=True)
class AutomaticSpeedResolution:
    surface_speed_m_min: Range
    source_range_m_min: Range
    source: str
    strategy_scale: float
    min_rpm: float
    max_rpm: float
    rpm_cap: float | None
    machine_limited: bool
    basis: str = "supplied_cutting_data"
    reference_urls: tuple[str, ...] = ()
    machine_surface_speed_scale: float = 1.0
    below_source_minimum: bool = False
    warnings: tuple[str, ...] = ()

    def as_dict(self) -> dict:
        return asdict(self)


def resolve_automatic_surface_speed(
    machine: MachineProfile,
    tool: ToolProfile,
    material: MaterialProfile,
    strategy: StrategyProfile,
    *,
    surface_speed: Range | None = None,
    rpm_cap: float | None = None,
) -> AutomaticSpeedResolution:
    """Resolve applicable speed data independently of milling chipload defaults.

    Explicit surface-speed bounds win over a tool/material override. Stored
    overrides receive the strategy scale, matching calculate's existing policy;
    explicit values do not. No range is inferred from the current operation RPM.
    Generic operation-specific defaults are used when neither is supplied.
    Generic defaults can be reduced below their starting range for a spindle-
    limited machine; explicit/tool-specific ranges require an actual overlap.
    Source identifies storage provenance, not manufacturer verification.
    """
    facing_endmill = strategy.name == "facing" and tool.family in {
        "flat_endmill", "single_flute_endmill", "bullnose_endmill"
    }
    if tool.family not in {"drill", "spot_drill", "face_mill"} and not facing_endmill:
        raise ValueError("automatic speed resolver supports drills, face mills and end mills used for facing")
    for name, value in (("diameter_mm", tool.diameter_mm), ("min_rpm", machine.min_rpm),
                        ("max_rpm", machine.max_rpm), ("rpm_cap", rpm_cap),
                        ("strategy.surface_speed_scale", strategy.surface_speed_scale)):
        if value is not None and (isinstance(value, bool) or not math.isfinite(value) or value <= 0):
            raise ValueError(f"{name} must be finite and positive")
    high_rpm = min(machine.max_rpm, rpm_cap) if rpm_cap is not None else machine.max_rpm
    if high_rpm < machine.min_rpm:
        raise ValueError("RPM cap/machine maximum is below the machine minimum")
    override = tool.material_overrides.get(material.name.lower())
    stored = override.surface_speed_m_min if override is not None else None
    selected = surface_speed if surface_speed is not None else stored
    generic = selected is None
    basis, references, warnings = "supplied_cutting_data", (), []
    if generic:
        if tool.family in {"drill", "spot_drill"}:
            data = _generic_drilling_data()
            material_name, tool_material = material.name.lower(), tool.tool_material.lower()
            try:
                pair = data["materials"][material_name][tool_material]
            except KeyError as exc:
                raise MissingDrillingSpeed(
                    f"no generic drilling speed data for {material_name} with {tool_material} drills"
                ) from exc
            selected = Range(*pair)
            source, basis = "generic_drilling", "generic_drill_technical_table"
            row_reference = data.get("row_references", {}).get(material_name, {}).get(tool_material)
            references = (row_reference or data["references"][tool_material],)
            note = data.get("row_notes", {}).get(material_name)
            if note:
                warnings.append(note)
            if tool.family == "spot_drill":
                warnings.append("Spot drilling uses a generic drill-speed baseline; engaged tip diameter is not modeled.")
            if material.name.lower() in {"acetal", "machinable_wax"}:
                basis = "generic_plastics_proxy"
                warnings.append("Drilling speed uses a broad plastics baseline; grade and heat removal are not modeled.")
            if material.name.lower() == "cast_iron" and tool.tool_material.lower() == "carbide":
                basis = "generic_cast_iron_proxy"
                warnings.append("Generic carbide cast-iron speed uses the malleable-cast table group; actual grade is not resolved.")
        else:
            try:
                selected = material.tooling[tool.tool_material.lower()].surface_speed_m_min
            except KeyError as exc:
                raise ValueError("no generic facing speed data for this material/tool material") from exc
            source, basis = "generic_facing", "material_milling_speed_profile"
            warnings.append("Facing speed uses generic material/tool-material milling data; insert grade and geometry are not modeled.")
        warnings.append("Generic cutting-speed starting values; tool-specific data or an optional override takes precedence.")
    else:
        source = "explicit" if surface_speed is not None else "tool_material_override"
    if any(isinstance(v, bool) or not math.isfinite(v) or v <= 0
           for v in (selected.minimum, selected.maximum)):
        raise ValueError("surface-speed bounds must be finite and positive")
    scale = 1.0 if surface_speed is not None else strategy.surface_speed_scale
    machine_scale = machine.surface_speed_scale if generic else 1.0
    if isinstance(machine_scale, bool) or not math.isfinite(machine_scale) or machine_scale <= 0:
        raise ValueError("machine.surface_speed_scale must be finite and positive")
    source_range = Range(selected.minimum * scale,
                         max(selected.minimum, selected.maximum * machine_scale) * scale)
    factor = math.pi * tool.diameter_mm / 1000
    low = max(source_range.minimum, machine.min_rpm * factor)
    high = min(source_range.maximum, high_rpm * factor)
    if not all(math.isfinite(v) and v > 0 for v in
               (factor, source_range.minimum, source_range.maximum, low, high)):
        raise ValueError("automatic speed bounds are outside the finite numeric range")
    below_source_minimum = generic and high >= machine.min_rpm * factor and high < source_range.minimum
    if below_source_minimum:
        low = high
        warnings.append("Spindle/RPM cap limits speed below the generic starting range; using the reachable maximum.")
    floor_speed = machine.min_rpm * factor
    if low > high and generic and tool.family in {"drill", "spot_drill"} and floor_speed > source_range.maximum:
        # Too large a drill for the spindle's slowest speed. The generic speed
        # is never raised to meet the minimum; say by how much it would be.
        top_rpm = source_range.maximum / factor
        steps = ["use a carbide drill"] if tool.tool_material.lower() == "hss" else []
        steps += ["mill the hole with an end mill",
                  "or enter a cutting speed to run it at the spindle's minimum anyway"]
        raise DrillBelowSpindleMinimum(
            f"A {tool.diameter_mm:g} mm {tool.tool_material.upper()} drill in {material.name} should turn at most "
            f"{top_rpm:.0f} rpm ({source_range.maximum:.1f} m/min), but the spindle's minimum is "
            f"{machine.min_rpm:.0f} rpm, {floor_speed / source_range.maximum * 100 - 100:.0f}% faster. "
            "Cutting-speed range does not overlap the machine's RPM limits: " + ", ".join(steps) + "."
        )
    if low > high:
        raise ValueError("cutting-speed range does not overlap machine RPM limits and optional RPM cap")
    return AutomaticSpeedResolution(
        surface_speed_m_min=Range(low, high), source_range_m_min=source_range,
        source=source,
        strategy_scale=scale, min_rpm=machine.min_rpm, max_rpm=high_rpm, rpm_cap=rpm_cap,
        machine_limited=(low != source_range.minimum or high != source_range.maximum),
        basis=basis, reference_urls=references, machine_surface_speed_scale=machine_scale,
        below_source_minimum=below_source_minimum, warnings=tuple(warnings),
    )


@lru_cache(maxsize=1)
def _generic_drilling_data() -> dict:
    path = resources.files("mymill_feeds") / "data" / "generic_drilling_speeds.yaml"
    return yaml.safe_load(path.read_text(encoding="utf-8"))
