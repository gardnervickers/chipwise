"""Typed Python interface to the Rust feeds calculator."""
from __future__ import annotations

from dataclasses import asdict, dataclass
from typing import Literal
from .native_backend import native


@dataclass(frozen=True)
class CircularFeedResult:
    contour_diameter_mm: float
    tool_center_diameter_mm: float
    contour_feed_mm_min: float
    tool_center_feed_mm_min: float
    contour_to_center_multiplier: float
    applied_multiplier: float
    input_reference: Literal["contour", "tool_center"]
    side: Literal["internal", "external"]
    max_feed_mm_min: float
    within_feed_limit: bool

    def as_dict(self) -> dict:
        return asdict(self)


@native
def planar_circular_feed(
    *,
    feed_mm_min: float,
    input_reference: Literal["contour", "tool_center"],
    contour_diameter_mm: float,
    cutter_diameter_mm: float,
    side: Literal["internal", "external"],
    max_feed_mm_min: float,
) -> CircularFeedResult:
    ...


HelicalFeedReference = Literal[
    "contour_xy", "contour_3d", "tool_center_xy", "tool_center_3d"
]


@dataclass(frozen=True)
class HelicalFeedResult:
    contour_diameter_mm: float
    tool_center_diameter_mm: float
    axial_pitch_mm_per_orbit: float
    input_reference: HelicalFeedReference
    side: Literal["internal", "external"]
    contour_xy_feed_mm_min: float
    contour_3d_feed_mm_min: float
    tool_center_xy_feed_mm_min: float
    tool_center_3d_feed_mm_min: float
    axial_feed_mm_min: float
    orbit_time_min: float
    applied_multiplier: float
    max_feed_mm_min: float
    within_feed_limit: bool
    max_axial_feed_mm_min: float | None
    within_axial_feed_limit: bool | None

    def as_dict(self) -> dict:
        return asdict(self)


@native
def helical_circular_feed(
    *,
    feed_mm_min: float,
    input_reference: HelicalFeedReference,
    contour_diameter_mm: float,
    cutter_diameter_mm: float,
    side: Literal["internal", "external"],
    axial_pitch_mm_per_orbit: float,
    max_feed_mm_min: float,
    max_axial_feed_mm_min: float | None = None,
) -> HelicalFeedResult:
    ...
