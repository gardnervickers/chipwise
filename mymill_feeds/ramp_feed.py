"""Typed Python interface to the Rust feeds calculator."""
from __future__ import annotations

from dataclasses import asdict, dataclass
from .native_backend import native


@dataclass(frozen=True)
class RampFeedResult:
    path_feed_mm_min: float
    axial_feed_mm_min: float
    ramp_angle_deg: float
    cutting_feed_ceiling_mm_min: float
    axial_feed_ceiling_mm_min: float
    machine_feed_ceiling_mm_min: float
    tool_feed_ceiling_mm_min: float | None
    tool_max_ramp_angle_deg: float | None
    limiting_factors: tuple[str, ...]
    cutting_feed_ratio: float
    tool_angle_limit_checked: bool
    entry_load_validated: bool = False
    basis: str = "kinematic_ceiling_selection"
    feed_reference: str = "tool_center_3d"
    slotting_feed_reference_mm_min: float | None = None
    slotting_feed_fraction: float | None = None
    ramp_capability_confirmed: bool = False

    def as_dict(self) -> dict:
        return asdict(self)


@native
def select_ramp_feed(
    *,
    cutting_feed_ceiling_mm_min: float,
    axial_feed_ceiling_mm_min: float,
    ramp_angle_deg: float,
    machine_feed_ceiling_mm_min: float,
    tool_feed_ceiling_mm_min: float | None = None,
    tool_max_ramp_angle_deg: float | None = None,
) -> RampFeedResult:
    ...


@native
def estimate_shallow_ramp_feed(
    *,
    slotting_feed_mm_min: float,
    ramp_capable: bool | None,
    ramp_angle_deg: float,
    axial_feed_ceiling_mm_min: float,
    machine_feed_ceiling_mm_min: float,
    tool_feed_ceiling_mm_min: float | None = None,
    tool_max_ramp_angle_deg: float | None = None,
) -> RampFeedResult:
    ...


@native
def adaptive_ramp_feed(
    *, context: dict | None, operation: str, cutter_family: str,
    cutter_diameter_mm: float, slotting_feed_mm_min: float,
    axial_feed_ceiling_mm_min: float, machine_feed_ceiling_mm_min: float,
    slotting_reference_valid: bool = True,
    milling_entry: bool = False,
) -> dict:
    ...
