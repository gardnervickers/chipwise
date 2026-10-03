"""Feed-reference conversion for constant-radius planar peripheral milling.

This is a kinematic conversion, not an engagement or cutting-load model.
"""
from __future__ import annotations

import math
from dataclasses import asdict, dataclass
from typing import Literal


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


def planar_circular_feed(
    *,
    feed_mm_min: float,
    input_reference: Literal["contour", "tool_center"],
    contour_diameter_mm: float,
    cutter_diameter_mm: float,
    side: Literal["internal", "external"],
    max_feed_mm_min: float,
) -> CircularFeedResult:
    """Convert contour advance to center-path feed, or inspect an existing feed.

    The contour diameter is the actual contact contour, not necessarily the
    nominal finished feature. The cutter diameter is the engaged diameter.
    Explicit tool_center input is passed through rather than corrected twice.
    No silent clamping: a feed exceeding the supplied cap is reported as such.
    This function covers planar motion only; helix/ramp geometry is not modeled.
    """
    for name, value in (
        ("feed_mm_min", feed_mm_min),
        ("contour_diameter_mm", contour_diameter_mm),
        ("cutter_diameter_mm", cutter_diameter_mm),
        ("max_feed_mm_min", max_feed_mm_min),
    ):
        if isinstance(value, bool) or not math.isfinite(value) or value <= 0:
            raise ValueError(f"{name} must be finite and positive")
    if side not in ("internal", "external"):
        raise ValueError("side must be internal or external")
    if input_reference not in ("contour", "tool_center"):
        raise ValueError("input_reference must be contour or tool_center")
    center_diameter = (
        contour_diameter_mm - cutter_diameter_mm
        if side == "internal" else contour_diameter_mm + cutter_diameter_mm
    )
    if center_diameter <= 0:
        raise ValueError("internal contour diameter must exceed cutter diameter")
    multiplier = center_diameter / contour_diameter_mm
    if not math.isfinite(multiplier) or multiplier <= 0:
        raise ValueError("circular feed conversion is outside the finite numeric range")
    if input_reference == "contour":
        center_feed = feed_mm_min * multiplier
        contour_feed = feed_mm_min
    else:
        center_feed = feed_mm_min
        contour_feed = feed_mm_min / multiplier
    if not all(math.isfinite(v) and v > 0 for v in (
        center_diameter, multiplier, center_feed, contour_feed,
    )):
        raise ValueError("circular feed conversion is outside the finite numeric range")
    return CircularFeedResult(
        contour_diameter_mm=contour_diameter_mm,
        tool_center_diameter_mm=center_diameter,
        contour_feed_mm_min=contour_feed,
        tool_center_feed_mm_min=center_feed,
        contour_to_center_multiplier=multiplier,
        applied_multiplier=multiplier if input_reference == "contour" else 1.0,
        input_reference=input_reference,
        side=side,
        max_feed_mm_min=max_feed_mm_min,
        within_feed_limit=center_feed <= max_feed_mm_min,
    )
