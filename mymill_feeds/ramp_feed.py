"""Select a ramp path feed within explicit kinematic ceilings.

This does not model bottom-edge cutting loads or establish tool ramp capability.
"""
from __future__ import annotations

import math
from dataclasses import asdict, dataclass, replace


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


def select_ramp_feed(
    *,
    cutting_feed_ceiling_mm_min: float,
    axial_feed_ceiling_mm_min: float,
    ramp_angle_deg: float,
    machine_feed_ceiling_mm_min: float,
    tool_feed_ceiling_mm_min: float | None = None,
    tool_max_ramp_angle_deg: float | None = None,
) -> RampFeedResult:
    """Return min(cutting, machine, tool, axial/sin(angle)) in 3D path units.

    All feeds refer to the tool center. The cutting ceiling must already have
    any circular correction applied and be expressed as total 3D path feed.
    Axial feed is an independent ceiling, not the desired ramp path feed. A
    caller may use the engine plunge heuristic as that ceiling but doing so
    does not validate axial entry loads. Optional tool ceilings require actual
    applicable tool data; omitted values are unknown, not verified limits.
    A zero-angle path is allowed; straight plunging (90 degrees) is separate.
    Reduced feeds can change chip thickness: no chipload-floor guarantee is
    implied by the original steady-cut recommendation.
    """
    for name, value in (
        ("cutting_feed_ceiling_mm_min", cutting_feed_ceiling_mm_min),
        ("axial_feed_ceiling_mm_min", axial_feed_ceiling_mm_min),
        ("machine_feed_ceiling_mm_min", machine_feed_ceiling_mm_min),
        ("tool_feed_ceiling_mm_min", tool_feed_ceiling_mm_min),
    ):
        if value is None and name == "tool_feed_ceiling_mm_min":
            continue
        if isinstance(value, bool) or not math.isfinite(value) or value <= 0:
            raise ValueError(f"{name} must be finite and positive")
    if isinstance(ramp_angle_deg, bool) or not math.isfinite(ramp_angle_deg) or not 0 <= ramp_angle_deg < 90:
        raise ValueError("ramp_angle_deg must be finite and in [0, 90)")
    if tool_max_ramp_angle_deg is not None:
        if (isinstance(tool_max_ramp_angle_deg, bool)
                or not math.isfinite(tool_max_ramp_angle_deg)
                or not 0 < tool_max_ramp_angle_deg < 90):
            raise ValueError("tool_max_ramp_angle_deg must be finite and in (0, 90)")
        if ramp_angle_deg > tool_max_ramp_angle_deg:
            raise ValueError("ramp angle exceeds the supplied tool limit; reduce angle or pitch")
    ceilings = {
        "cutting": cutting_feed_ceiling_mm_min,
        "machine": machine_feed_ceiling_mm_min,
    }
    if tool_feed_ceiling_mm_min is not None:
        ceilings["tool"] = tool_feed_ceiling_mm_min
    sine = math.sin(math.radians(ramp_angle_deg))
    if sine > 0:
        ceilings["axial"] = axial_feed_ceiling_mm_min / sine
    feed = min(ceilings.values())
    axial = feed * sine
    return RampFeedResult(
        path_feed_mm_min=feed, axial_feed_mm_min=axial,
        ramp_angle_deg=ramp_angle_deg,
        cutting_feed_ceiling_mm_min=cutting_feed_ceiling_mm_min,
        axial_feed_ceiling_mm_min=axial_feed_ceiling_mm_min,
        machine_feed_ceiling_mm_min=machine_feed_ceiling_mm_min,
        tool_feed_ceiling_mm_min=tool_feed_ceiling_mm_min,
        tool_max_ramp_angle_deg=tool_max_ramp_angle_deg,
        limiting_factors=tuple(name for name, cap in ceilings.items() if cap == feed),
        cutting_feed_ratio=feed / cutting_feed_ceiling_mm_min,
        tool_angle_limit_checked=tool_max_ramp_angle_deg is not None,
    )


SHALLOW_RAMP_MAX_ANGLE_DEG = 3.0
SHALLOW_RAMP_FEED_FRACTION = 0.5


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
    """Estimate a shallow ramp at half an applicable full-width slotting feed.

    Slotting feed must already be corrected to tool-center 3D path units. Tool
    ramp capability must be explicitly confirmed; a preset angle is not proof.
    The 3-degree eligibility cutoff and 50% fraction are engineering policy,
    not manufacturer limits or a physical ramp-load model. Unknown capability
    or ineligible geometry raises ValueError; adapters should preserve their
    explicit source ramp feed in those cases, with an explanation.
    """
    if ramp_capable is not True:
        raise ValueError("ramp capability is not confirmed; preserve source ramp feed")
    if (isinstance(ramp_angle_deg, bool) or not math.isfinite(ramp_angle_deg)
            or not 0 < ramp_angle_deg <= SHALLOW_RAMP_MAX_ANGLE_DEG):
        raise ValueError("estimated ramp feed requires known angle in (0, 3] degrees; preserve source ramp feed")
    if isinstance(slotting_feed_mm_min, bool) or not math.isfinite(slotting_feed_mm_min) or slotting_feed_mm_min <= 0:
        raise ValueError("slotting_feed_mm_min must be finite and positive")
    result = select_ramp_feed(
        cutting_feed_ceiling_mm_min=slotting_feed_mm_min * SHALLOW_RAMP_FEED_FRACTION,
        axial_feed_ceiling_mm_min=axial_feed_ceiling_mm_min,
        ramp_angle_deg=ramp_angle_deg,
        machine_feed_ceiling_mm_min=machine_feed_ceiling_mm_min,
        tool_feed_ceiling_mm_min=tool_feed_ceiling_mm_min,
        tool_max_ramp_angle_deg=tool_max_ramp_angle_deg,
    )
    return replace(result, basis="half_slotting_feed_heuristic",
                   slotting_feed_reference_mm_min=slotting_feed_mm_min,
                   slotting_feed_fraction=SHALLOW_RAMP_FEED_FRACTION,
                   cutting_feed_ratio=result.path_feed_mm_min / slotting_feed_mm_min,
                   ramp_capability_confirmed=True)


def adaptive_ramp_feed(
    *, context: dict | None, operation: str, cutter_family: str,
    cutter_diameter_mm: float, slotting_feed_mm_min: float,
    axial_feed_ceiling_mm_min: float, machine_feed_ceiling_mm_min: float,
    slotting_reference_valid: bool = True,
    milling_entry: bool = False,
) -> dict:
    """Generic shallow helix estimate; preserve source for unsupported entries.

    The full-width reference is peripheral XY feed at the cutting spindle RPM,
    without radial chip thinning. Configured geometry is an assumed envelope,
    not a measurement of generated stock engagement or a tool capability claim.
    """
    context = context if isinstance(context, dict) else {}

    def finite_number(value):
        return (not isinstance(value, bool) and isinstance(value, (int, float))
                and math.isfinite(value))

    source = context.get("source_feed_mm_min")
    if not finite_number(source) or source <= 0:
        source = None

    def preserve(reason):
        return {"status": "preserved" if source is not None else "unavailable",
                "reason": reason, "path_feed_mm_min": source,
                "source_feed_mm_min": source,
                "ramp_capability_confirmed": False,
                "entry_load_validated": False}

    # Other milling adapters must explicitly declare their resolved process;
    # an arbitrary operation label never establishes milling entry semantics.
    if operation not in {"adaptive", "adaptive2d"} and milling_entry is not True:
        return preserve("unsupported_operation_entry")
    if context.get("enabled") is not True:
        return preserve("entry_disabled_or_unknown")
    if context.get("type") != "helix" or context.get("feed_reference") != "tool_center_3d":
        return preserve("unsupported_entry_geometry_or_feed_reference")
    if cutter_family not in {"flat_endmill", "single_flute_endmill"}:
        return preserve("unsupported_generic_entry_tool")
    angle = context.get("angle_deg")
    low = context.get("min_center_diameter_mm")
    high = context.get("max_center_diameter_mm")
    taper = context.get("taper_angle_deg")
    step = context.get("max_stepdown_mm")
    if not finite_number(angle) or not 0 < angle <= SHALLOW_RAMP_MAX_ANGLE_DEG:
        return preserve("requires_shallow_nominal_angle_in_0_to_3_degrees")
    if (not finite_number(low) or not finite_number(high)
            or not 0 < low <= high):
        return preserve("requires_positive_ordered_center_diameter_bounds")
    if not finite_number(taper) or not 0 <= taper < 90:
        return preserve("requires_known_nonnegative_taper_angle")
    if step is not None and (not finite_number(step) or step <= 0):
        return preserve("invalid_maximum_ramp_stepdown")
    for value in (cutter_diameter_mm, slotting_feed_mm_min,
                  axial_feed_ceiling_mm_min, machine_feed_ceiling_mm_min):
        if not finite_number(value) or value <= 0:
            raise ValueError("Ramp reference feeds and cutter diameter must be finite and positive")
    if slotting_reference_valid is not True:
        return preserve("no_valid_full_width_slotting_reference_at_entry_pitch")
    # Assume pitch is bounded by the nominal angle at the largest configured
    # diameter. At smaller diameters the same pitch increases axial slope.
    slope = math.tan(math.radians(angle))
    radial_slope = math.tan(math.radians(taper))
    coupling = slope * radial_slope
    if coupling >= 1:
        return preserve("incompatible_nominal_and_taper_angles")
    # tan(angle) = dz / sqrt((r*dtheta)**2 + dr**2), dr=dz*tan(taper).
    pitch_cap = math.pi * high * slope / math.sqrt(1 - coupling**2)
    if step is not None:
        pitch_cap = min(pitch_cap, step)
    if not math.isfinite(pitch_cap) or pitch_cap <= 0:
        return preserve("invalid_configured_pitch_envelope")
    axial_angle = math.degrees(math.atan(pitch_cap / (math.pi * low)))
    if axial_angle >= 90:
        return preserve("invalid_configured_axial_angle_envelope")
    factor = low / (low + cutter_diameter_mm)
    # Using corrected XY feed directly as a total 3D ceiling is conservative:
    # tangential feed cannot exceed it. No 1/cos speedup is assumed for taper.
    cutting_cap = slotting_feed_mm_min * factor
    selected = select_ramp_feed(
        cutting_feed_ceiling_mm_min=cutting_cap,
        axial_feed_ceiling_mm_min=axial_feed_ceiling_mm_min,
        ramp_angle_deg=axial_angle,
        machine_feed_ceiling_mm_min=machine_feed_ceiling_mm_min,
    )
    result = selected.as_dict()
    result.update(status="estimated", reason="generic_shallow_helix_assumption",
                  basis="reduced_slotting_profile_configured_helix_envelope",
                  source_feed_mm_min=source,
                  slotting_feed_reference_mm_min=slotting_feed_mm_min,
                  slotting_feed_reference="peripheral_xy_at_cutting_rpm",
                  slotting_feed_fraction=1.0,
                  circular_feed_factor=factor,
                  nominal_ramp_angle_deg=angle,
                  min_center_diameter_mm=low, max_center_diameter_mm=high,
                  taper_angle_deg=taper, pitch_ceiling_mm_per_orbit=pitch_cap,
                  geometry_basis="configured_bounds_assumption",
                  generic_center_cutting_assumed=True,
                  axial_feed_basis="engine_plunge_heuristic",
                  axial_feed_is_upper_bound=True,
                  cutting_feed_ratio=selected.path_feed_mm_min / slotting_feed_mm_min)
    return result
