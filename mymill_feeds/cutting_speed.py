"""Typed Python interface to the Rust feeds calculator."""
from __future__ import annotations

from dataclasses import asdict, dataclass

from .models import MachineProfile, MaterialProfile, Range, StrategyProfile, ToolProfile
from .native_backend import native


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


@native
def resolve_automatic_surface_speed(
    machine: MachineProfile,
    tool: ToolProfile,
    material: MaterialProfile,
    strategy: StrategyProfile,
    *,
    surface_speed: Range | None = None,
    rpm_cap: float | None = None,
) -> AutomaticSpeedResolution:
    ...
