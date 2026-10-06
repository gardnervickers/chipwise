"""Feed-reference conversion for constant-radius planar and helical paths.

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
    """Convert constant-radius, constant-pitch XY helices at equal orbit time.

    Pitch is signed Z travel per complete path orbit, not per spindle revolution.
    The caller must distinguish XY projected feed from total 3D path feed, and
    contact-contour advance from tool-center advance. The engaged cutter diameter
    must be supplied; this function cannot infer it from nominal tool geometry.
    The main cap applies to total tool-center speed. An omitted axial cap leaves
    that check unknown. Neither cap clamps the result or establishes cut validity.
    """
    if input_reference not in (
        "contour_xy", "contour_3d", "tool_center_xy", "tool_center_3d"
    ):
        raise ValueError("input_reference must explicitly name contour/tool_center and xy/3d")
    if isinstance(axial_pitch_mm_per_orbit, bool) or not math.isfinite(axial_pitch_mm_per_orbit):
        raise ValueError("axial_pitch_mm_per_orbit must be finite")
    if max_axial_feed_mm_min is not None and (
        isinstance(max_axial_feed_mm_min, bool)
        or not math.isfinite(max_axial_feed_mm_min) or max_axial_feed_mm_min <= 0
    ):
        raise ValueError("max_axial_feed_mm_min must be finite and positive")
    # Reuse the planar geometry and scalar validation without changing its API.
    planar = planar_circular_feed(
        feed_mm_min=feed_mm_min, input_reference="tool_center",
        contour_diameter_mm=contour_diameter_mm, cutter_diameter_mm=cutter_diameter_mm,
        side=side, max_feed_mm_min=max_feed_mm_min,
    )
    contour_xy = math.pi * contour_diameter_mm
    center_xy = math.pi * planar.tool_center_diameter_mm
    pitch = axial_pitch_mm_per_orbit
    lengths = {
        "contour_xy": contour_xy,
        "contour_3d": math.hypot(contour_xy, pitch),
        "tool_center_xy": center_xy,
        "tool_center_3d": math.hypot(center_xy, pitch),
    }
    reference_length = lengths[input_reference]
    if not all(math.isfinite(v) and v > 0 for v in lengths.values()):
        raise ValueError("helical feed conversion is outside the finite numeric range")
    orbit_time = reference_length / feed_mm_min
    if not math.isfinite(orbit_time) or orbit_time <= 0:
        raise ValueError("helical feed conversion is outside the finite numeric range")
    feeds = {key: (feed_mm_min if key == input_reference else length / orbit_time)
             for key, length in lengths.items()}
    axial_feed = pitch / orbit_time
    multiplier = feeds["tool_center_3d"] / feed_mm_min
    if (not all(math.isfinite(v) and v > 0 for v in (*feeds.values(), multiplier))
            or not math.isfinite(axial_feed) or (pitch != 0 and axial_feed == 0)):
        raise ValueError("helical feed conversion is outside the finite numeric range")
    return HelicalFeedResult(
        contour_diameter_mm=contour_diameter_mm,
        tool_center_diameter_mm=planar.tool_center_diameter_mm,
        axial_pitch_mm_per_orbit=pitch, input_reference=input_reference, side=side,
        contour_xy_feed_mm_min=feeds["contour_xy"],
        contour_3d_feed_mm_min=feeds["contour_3d"],
        tool_center_xy_feed_mm_min=feeds["tool_center_xy"],
        tool_center_3d_feed_mm_min=feeds["tool_center_3d"],
        axial_feed_mm_min=axial_feed, orbit_time_min=orbit_time,
        applied_multiplier=multiplier, max_feed_mm_min=max_feed_mm_min,
        within_feed_limit=feeds["tool_center_3d"] <= max_feed_mm_min,
        max_axial_feed_mm_min=max_axial_feed_mm_min,
        within_axial_feed_limit=(None if max_axial_feed_mm_min is None
                                else abs(axial_feed) <= max_axial_feed_mm_min),
    )
