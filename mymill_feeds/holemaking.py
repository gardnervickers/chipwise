"""Deep-hole drilling derating, tapping, reaming and thread milling.

These calculations reuse the material and machine profiles. Each result says
which parts are table/rule-of-thumb data and which are modeled.
"""
from __future__ import annotations

import math
from dataclasses import asdict, dataclass, field, replace
from functools import lru_cache

import yaml

from .engine import (
    MIN_KIENZLE_CHIP_THICKNESS_MM, REFERENCE_CHIP_THICKNESS_MM, TOOL_WEAR_POWER_FACTOR, _spindle_capability, evaluate_cut,
)
from .models import (
    CutConstraints, MachineProfile, MaterialProfile, Range, RecommendationRequest, StrategyProfile, ToolProfile,
)
from .package_files import package_folder
from .path_feed import planar_circular_feed

DEEP_HOLE_REFERENCE = "https://images.toolsid.com/unibit/items/pdf/reference-guide.pdf"
# (minimum depth/diameter, speed multiplier, feed multiplier). Irwin/Unibit
# metal drilling reference guide; 6xD uses the conservative end of 35-40%.
DEEP_HOLE_FACTORS = (
    (6.0, 0.60, 0.80),
    (5.0, 0.70, 0.80),
    (4.0, 0.80, 0.90),
    (3.0, 0.90, 0.90),
)


@dataclass(frozen=True)
class DeepHoleDerating:
    depth_to_diameter: float
    surface_speed_scale: float
    feed_scale: float
    beyond_table: bool
    reference_url: str = DEEP_HOLE_REFERENCE

    def as_dict(self) -> dict:
        return asdict(self)


def deep_hole_derating(depth_mm: float, diameter_mm: float) -> DeepHoleDerating:
    """Step reductions for holes three or more diameters deep."""
    if not (math.isfinite(depth_mm) and depth_mm > 0 and math.isfinite(diameter_mm) and diameter_mm > 0):
        raise ValueError("depth and diameter must be finite and positive")
    ratio = depth_mm / diameter_mm
    for threshold, speed, feed in DEEP_HOLE_FACTORS:
        if ratio >= threshold:
            return DeepHoleDerating(ratio, speed, feed, beyond_table=ratio > 6.0)
    return DeepHoleDerating(ratio, 1.0, 1.0, beyond_table=False)


# ---------------------------------------------------------------- tapping

# A single pilot is kept to sizes machinists use: at least about a twist
# drill's web, 10-15% of its diameter, since a smaller pilot leaves the chisel
# edge cutting, and short of the drill's own size, since a pilot much closer
# to it leaves only the corners of the lips cutting, which wear and grab.
PILOT_MIN_FRACTION = 0.15
PILOT_MAX_FRACTION = 0.85


@dataclass(frozen=True)
class PilotPlan:
    """Smaller drills that let a drill too heavy for the spindle cut its hole in steps."""

    diameter_mm: float
    # One pilot: any size in this range fits the spindle, drilling it and opening it.
    pilot_range_mm: Range | None = None
    # Otherwise the drills to step up through before this one, smallest first.
    steps_mm: tuple[float, ...] = ()

    def text(self) -> str:
        if self.pilot_range_mm is not None:
            return (f"drill a {self.pilot_range_mm.minimum:.1f}-{self.pilot_range_mm.maximum:.1f} mm pilot hole "
                    "first and open it up with this drill")
        sizes = ", ".join(f"{size:.1f}" for size in self.steps_mm[:-1]) + f" and {self.steps_mm[-1]:.1f}"
        return f"step the hole up through {sizes} mm drills to this {self.diameter_mm:g} mm drill"


def pilot_plan(machine: MachineProfile, *, diameter_mm: float, torque_nm: float, rpm: float,
               pilot_diameter_mm: float | None = None, max_drills: int = 4) -> PilotPlan | None:
    """Pilot sizes for a drill that needs more torque than the spindle has.

    torque_nm is what the drill needs at rpm, opening pilot_diameter_mm if one
    is given. At the same feed per revolution, a drill of diameter D opening a
    hole of diameter d needs (D^2 - d^2) / D^2 of its solid-hole torque, and a
    drill of diameter d drilling solid needs d^2 / D^2 of it. Each smaller drill
    runs at the same cutting speed, so at a higher RPM, where the spindle can
    have less torque. One pilot when one fits, else two or three smaller drills
    that step the hole up in equal areas; None when no plan of up to
    max_drills drills fits.
    """
    solid_need = torque_nm * diameter_mm**2 / (diameter_mm**2 - (pilot_diameter_mm or 0.0)**2)
    speed = rpm * math.pi * diameter_mm

    def fits(outer: float, inner: float) -> bool:
        outer_rpm = min(max(speed / (math.pi * outer), machine.min_rpm), machine.max_rpm)
        return solid_need * (outer**2 - inner**2) / diameter_mm**2 <= _spindle_capability(machine, outer_rpm)[0]

    have = _spindle_capability(machine, rpm)[0]
    if have >= solid_need:
        return None
    low = max(diameter_mm * math.sqrt(1.0 - have / solid_need), PILOT_MIN_FRACTION * diameter_mm)
    low = math.ceil(low * 10.0 - 1e-9) / 10.0
    # The pilot drill's own need grows faster with its size than its torque.
    small, large = 0.0, diameter_mm
    for _ in range(40):
        middle = (small + large) / 2.0
        small, large = (middle, large) if fits(middle, 0.0) else (small, middle)
    high = math.floor(min(small, PILOT_MAX_FRACTION * diameter_mm) * 10.0 + 1e-9) / 10.0
    if low <= high:
        return PilotPlan(diameter_mm=diameter_mm, pilot_range_mm=Range(low, high))
    for drills in range(3, max_drills + 1):
        steps = tuple(round(diameter_mm * math.sqrt(k / drills), 1) for k in range(1, drills))
        sizes = (0.0, *steps, diameter_mm)
        if all(fits(outer, inner) for inner, outer in zip(sizes, sizes[1:])):
            return PilotPlan(diameter_mm=diameter_mm, steps_mm=steps)
    return None


@lru_cache(maxsize=1)
def _tapping_data() -> dict:
    path = package_folder() / "data" / "tapping_speeds.yaml"
    return yaml.safe_load(path.read_text(encoding="utf-8"))


@dataclass(frozen=True)
class TappingResult:
    rpm: float
    feed_mm_min: float
    pitch_mm: float
    surface_speed_m_min: float
    surface_speed_range_m_min: Range
    torque_nm: float
    available_torque_nm: float
    spindle_range: str | None
    valid: bool
    violations: dict[str, float]
    warnings: list[str]
    reference_url: str
    basis: str = "tap_speed_table_feed_equals_pitch"

    def as_dict(self) -> dict:
        return asdict(self)


def calculate_tapping(
    machine: MachineProfile,
    material: MaterialProfile,
    *,
    nominal_diameter_mm: float,
    pitch_mm: float,
    tap_drill_mm: float | None = None,
    tap_flutes: int = 3,
    chamfer_threads: float = 3.0,
    rpm_cap: float | None = None,
    surface_speed: Range | None = None,
    speed_fraction: float = 0.0,
) -> TappingResult:
    """Cutting-tap speed from a published HSS tap table; feed is exactly pitch x rpm.

    Torque is estimated from first principles: energy per revolution is the
    specific cutting energy times the thread-groove volume removed in one pitch
    (about half the annulus between tap drill and major diameter for a 60-degree
    form), and torque = energy / 2 pi. It matches the common empirical form
    P^2 D kc / 8000 for standard tap drills. Form taps and friction in long
    threads are not modeled.
    """
    for name, value in (("nominal_diameter_mm", nominal_diameter_mm), ("pitch_mm", pitch_mm),
                        ("chamfer_threads", chamfer_threads)):
        if isinstance(value, bool) or not math.isfinite(value) or value <= 0:
            raise ValueError(f"{name} must be finite and positive")
    if tap_flutes < 1:
        raise ValueError("tap_flutes must be at least 1")
    drill = tap_drill_mm if tap_drill_mm is not None else nominal_diameter_mm - pitch_mm
    if not 0 < drill < nominal_diameter_mm:
        raise ValueError("tap drill must be smaller than the nominal diameter")
    data = _tapping_data()
    warnings: list[str] = []
    if surface_speed is None:
        try:
            low, high = data["materials"][material.name.lower()]
        except KeyError as exc:
            raise ValueError(f"no tapping speed data for {material.name}") from exc
        surface_speed = Range(low, high)
        if material.name.lower() in data.get("proxies", {}):
            warnings.append(data["proxies"][material.name.lower()])
    top_rpm = min(machine.max_rpm, rpm_cap) if rpm_cap is not None else machine.max_rpm
    rpm_low = surface_speed.minimum * 1000.0 / (math.pi * nominal_diameter_mm)
    rpm_high = surface_speed.maximum * 1000.0 / (math.pi * nominal_diameter_mm)
    # Default to the low end of the range: reversal at depth and chip packing
    # favor conservative speed, and the feed is fixed by the pitch anyway.
    # speed_fraction (0-1, the palette's intensity) moves toward the top.
    fraction = min(1.0, max(0.0, speed_fraction))
    rpm = max(machine.min_rpm, min(rpm_low + (rpm_high - rpm_low) * fraction, top_rpm))
    violations: dict[str, float] = {}
    if rpm > rpm_high * (1 + 1e-9):
        violations["surface_speed_max"] = (rpm - rpm_high) / rpm_high
        warnings.append("Spindle minimum exceeds the tap speed range for this size.")
    if rpm < rpm_low * (1 - 1e-9):
        warnings.append("Spindle limit is below the tap speed range; tapping slower is safe.")
    feed = pitch_mm * rpm
    if feed > machine.max_feed_mm_min:
        violations["feed_max"] = (feed - machine.max_feed_mm_min) / machine.max_feed_mm_min

    groove_area = 0.5 * math.pi / 4.0 * (nominal_diameter_mm**2 - drill**2)
    # The chamfer's teeth share the thread depth the tap cuts, (D - d) / 2: with
    # a standard tap drill (d = D - P) that is P / 2, and a larger tap drill
    # leaves a shallower thread and so a thinner chip on each tooth.
    chip = (nominal_diameter_mm - drill) / 2.0 / (chamfer_threads * tap_flutes)
    chip_factor = max(1.0, (REFERENCE_CHIP_THICKNESS_MM / max(chip, MIN_KIENZLE_CHIP_THICKNESS_MM)) ** material.chip_thickness_exponent)
    specific_energy = (material.unit_power_kw_per_cm3_min * 60000.0 * chip_factor * TOOL_WEAR_POWER_FACTOR
                       * machine.energy_factor(material.name))
    torque_nm = specific_energy * groove_area * pitch_mm / (2.0 * math.pi) / 1000.0
    available, _power, spindle_range, gap = _spindle_capability(machine, rpm)
    if torque_nm > available:
        violations["torque_max"] = (torque_nm - available) / available
    if gap:
        violations["rpm_range_gap"] = gap
    warnings.append("Rigid tapping or a tension/compression holder is assumed; feed must equal pitch x rpm exactly.")
    return TappingResult(
        rpm=rpm, feed_mm_min=feed, pitch_mm=pitch_mm,
        surface_speed_m_min=math.pi * nominal_diameter_mm * rpm / 1000.0,
        surface_speed_range_m_min=surface_speed, torque_nm=torque_nm, available_torque_nm=available,
        spindle_range=spindle_range, valid=not violations, violations=violations, warnings=warnings,
        reference_url=data["reference"],
    )


# ---------------------------------------------------------------- reaming

REAMING_RULE = ("Reaming speed 1/2-2/3 of drilling speed and feed 2-3x drilling feed per revolution "
                "(common machining rule of thumb).")


def reaming_ranges(drill_speed: Range, drill_feed_per_rev: Range) -> tuple[Range, Range]:
    """Convert drilling ranges into reaming ranges by the 2/3 speed, 2-3x feed rule."""
    return (
        Range(drill_speed.minimum * 0.5, drill_speed.maximum * (2.0 / 3.0)),
        Range(drill_feed_per_rev.minimum * 2.0, drill_feed_per_rev.maximum * 3.0),
    )


@dataclass(frozen=True)
class ReamingResult:
    rpm: float
    feed_mm_min: float
    feed_per_rev_mm: float
    surface_speed_m_min: float
    surface_speed_range_m_min: Range
    feed_per_rev_range_mm: Range
    stock_per_side_mm: float
    torque_nm: float
    available_torque_nm: float
    power_kw: float
    spindle_range: str | None
    valid: bool
    violations: dict[str, float]
    warnings: list[str]
    basis: str = REAMING_RULE

    def as_dict(self) -> dict:
        return asdict(self)


def calculate_reaming(
    machine: MachineProfile,
    material: MaterialProfile,
    *,
    reamer_diameter_mm: float,
    pilot_diameter_mm: float,
    tool_material: str = "hss",
    depth_mm: float | None = None,
    speed_fraction: float = 1.0,
    feed_fraction: float = 0.5,
) -> ReamingResult:
    """Reaming from the drilling speed table and drill-equivalent feed per revolution.

    Drill-equivalent feed per revolution is the material's per-edge chipload
    ratio x D x 2 lips, the basis spot drills use. Twist drills take their feed
    from RedLine's drill feed tables instead, which mostly run higher (about
    twice as high for HSS). Speed is taken at the top of the reaming range that
    the spindle reaches and feed at the middle of its range (too little feed
    burnishes). Load is the annulus between pilot and reamer.
    """
    from .cutting_speed import resolve_automatic_surface_speed

    for name, fraction in (("speed_fraction", speed_fraction), ("feed_fraction", feed_fraction)):
        if isinstance(fraction, bool) or not math.isfinite(fraction) or not 0 <= fraction <= 1:
            raise ValueError(f"{name} must be between zero and one")
    if not 0 < pilot_diameter_mm < reamer_diameter_mm:
        raise ValueError("pilot hole must be smaller than the reamer")
    stock = (reamer_diameter_mm - pilot_diameter_mm) / 2.0
    warnings: list[str] = []
    if not 0.05 <= stock <= 0.3:
        warnings.append(f"Stock per side {stock:.3f} mm is outside the usual reaming allowance of roughly 0.1-0.2 mm.")
    drill_tool = ToolProfile(name="reamer-equivalent drill", tool_material=tool_material.lower(),
                             diameter_mm=reamer_diameter_mm, flutes=2, stickout_mm=reamer_diameter_mm * 4,
                             family="drill")
    speed_source = resolve_automatic_surface_speed(machine, drill_tool, material, StrategyProfile(name="reaming"))
    try:
        ratio = material.tooling[tool_material.lower()].chipload_ratio
    except KeyError as exc:
        raise ValueError(f"no {tool_material} data for {material.name}") from exc
    drill_feed = Range(ratio.minimum * reamer_diameter_mm * 2, ratio.maximum * reamer_diameter_mm * 2)
    speed_range, feed_range = reaming_ranges(speed_source.source_range_m_min, drill_feed)
    if depth_mm is not None:
        derating = deep_hole_derating(depth_mm, reamer_diameter_mm)
        speed_range = Range(speed_range.minimum * derating.surface_speed_scale,
                            speed_range.maximum * derating.surface_speed_scale)
    factor = math.pi * reamer_diameter_mm / 1000.0
    selected_speed = (speed_range.maximum if speed_fraction == 1.0 else
                      speed_range.minimum + speed_range.span * speed_fraction)
    rpm = min(selected_speed / factor, machine.max_rpm)
    violations: dict[str, float] = {}
    if rpm < machine.min_rpm:
        violations["rpm_min"] = (machine.min_rpm - rpm) / machine.min_rpm
        rpm = machine.min_rpm
    if rpm * factor < speed_range.minimum:
        warnings.append("Spindle maximum is below the reaming speed range; reaming slower is safe.")
    feed_per_rev = (feed_range.midpoint if feed_fraction == 0.5 else
                    feed_range.minimum + feed_range.span * feed_fraction)
    feed = feed_per_rev * rpm
    if feed > machine.max_feed_mm_min:
        violations["feed_max"] = (feed - machine.max_feed_mm_min) / machine.max_feed_mm_min
    mrr = feed * math.pi / 4.0 * (reamer_diameter_mm**2 - pilot_diameter_mm**2) / 1000.0
    power = mrr * material.unit_power_kw_per_cm3_min * TOOL_WEAR_POWER_FACTOR * machine.energy_factor(material.name) * (
        (REFERENCE_CHIP_THICKNESS_MM / MIN_KIENZLE_CHIP_THICKNESS_MM) ** material.chip_thickness_exponent)
    torque = power * 9549.296585513721 / rpm
    available, spindle_power, spindle_range, gap = _spindle_capability(machine, rpm)
    if torque > available:
        violations["torque_max"] = (torque - available) / available
    if power > spindle_power * machine.power_scale:
        violations["power_max"] = power / (spindle_power * machine.power_scale) - 1.0
    if gap:
        violations["rpm_range_gap"] = gap
    return ReamingResult(
        rpm=rpm, feed_mm_min=feed, feed_per_rev_mm=feed_per_rev, surface_speed_m_min=rpm * factor,
        surface_speed_range_m_min=speed_range, feed_per_rev_range_mm=feed_range, stock_per_side_mm=stock,
        torque_nm=torque, available_torque_nm=available, power_kw=power, spindle_range=spindle_range,
        valid=not violations, violations=violations, warnings=warnings + list(speed_source.warnings),
    )


# ---------------------------------------------------------------- thread milling

@dataclass(frozen=True)
class ThreadMillResult:
    rpm: float
    surface_speed_m_min: float
    feed_per_tooth_mm: float
    contour_feed_mm_min: float
    tool_center_feed_mm_min: float
    radial_passes: int
    radial_depth_per_pass_mm: float
    engagement_angle_deg: float
    equivalent_woc_mm: float
    deflection_mm: float
    power_kw: float
    torque_nm: float
    valid: bool
    violations: dict[str, float]
    warnings: list[str]
    constraint_utilization: dict[str, float] = field(default_factory=dict)
    peak_cutting_force_n: float = 0.0

    @property
    def cutting_force_n(self) -> float:
        """Average tangential force from the reported model power and speed.

        This is the same unit conversion used by the steady-cut engine.  It
        adds no serialized field or separate load model to legacy results.
        """
        return 60000.0 * self.power_kw / self.surface_speed_m_min

    def as_dict(self) -> dict:
        return asdict(self)


def circular_engagement_deg(*, cut_radius_mm: float, wall_radius_mm: float, cutter_diameter_mm: float,
                            internal: bool) -> float:
    """Engagement angle of a cutter on a circular path, cutting a wall at wall_radius out to cut_radius.

    Internal: cutter centre on Rp = cut - r, existing wall at a smaller radius.
    External: Rp = cut + r, existing wall at a larger radius. Internal cuts
    engage more than a straight cut of the same depth; external cuts less.
    """
    r = cutter_diameter_mm / 2.0
    if internal:
        path = cut_radius_mm - r
        if path <= 0 or wall_radius_mm >= cut_radius_mm:
            raise ValueError("thread mill must be smaller than the thread minor diameter")
        cos_theta = (wall_radius_mm**2 - path**2 - r**2) / (2.0 * path * r)
    else:
        path = cut_radius_mm + r
        if wall_radius_mm <= cut_radius_mm:
            raise ValueError("external wall must lie outside the cut radius")
        cos_theta = (path**2 + r**2 - wall_radius_mm**2) / (2.0 * path * r)
    return math.degrees(math.acos(max(-1.0, min(1.0, cos_theta))))


def calculate_thread_milling(
    machine: MachineProfile,
    tool: ToolProfile,
    material: MaterialProfile,
    strategy: StrategyProfile,
    *,
    major_diameter_mm: float,
    pitch_mm: float,
    internal: bool = True,
    engaged_length_mm: float | None = None,
    max_radial_passes: int = 4,
    surface_speed: Range | None = None,
    chipload: Range | None = None,
    max_cutting_force_n: float | None = None,
) -> ThreadMillResult:
    """Single-form or multi-row thread milling by helical interpolation.

    Radial depth is the basic ISO/UN thread depth: 0.5413 P internal, 0.6134 P
    external. The engagement on the circular path is converted to an equivalent
    straight-cut stepover, the steady-cut model is evaluated with radial chip
    thinning on, and the result is split into more radial passes until
    deflection and machine limits are met. Feed is reported at the thread
    contact contour and converted to the tool-centre path for the controller.
    """
    from .calculator import resolve_defaults, resolve_surface_speed

    if max_cutting_force_n is not None and (isinstance(max_cutting_force_n, bool)
            or not math.isfinite(max_cutting_force_n) or max_cutting_force_n <= 0):
        raise ValueError("max_cutting_force_n must be finite and positive")
    if not (math.isfinite(major_diameter_mm) and major_diameter_mm > 0 and math.isfinite(pitch_mm) and pitch_mm > 0):
        raise ValueError("major diameter and pitch must be finite and positive")
    depth = (0.5413 if internal else 0.6134) * pitch_mm
    length = engaged_length_mm if engaged_length_mm is not None else pitch_mm
    defaults = resolve_defaults(machine, tool, material, strategy, surface_speed=surface_speed, chipload=chipload)
    speed, warnings = resolve_surface_speed(machine, tool, material, strategy, defaults, surface_speed=surface_speed)
    chip = chipload or defaults["chipload"].final_range
    last = None
    for passes in range(1, max(1, max_radial_passes) + 1):
        per_pass = depth / passes
        # Pass k cuts from the previous wall to its own radius; take the worst pass.
        major_r = major_diameter_mm / 2.0
        if internal:
            radii = [major_r - depth + per_pass * k for k in range(passes + 1)]
            pairs = [(radii[k + 1], radii[k]) for k in range(passes)]
        else:
            radii = [major_r - per_pass * k for k in range(passes + 1)]
            pairs = [(radii[k + 1], radii[k]) for k in range(passes)]
        angles = [
            circular_engagement_deg(cut_radius_mm=cut_r, wall_radius_mm=wall_r,
                                    cutter_diameter_mm=tool.diameter_mm, internal=internal)
            for cut_r, wall_r in pairs
        ]
        angle = max(angles)
        woc = tool.diameter_mm / 2.0 * (1.0 - math.cos(math.radians(angle)))
        request = RecommendationRequest(
            machine=machine, tool=tool, material=material, strategy=strategy,
            constraints=CutConstraints(
                doc_mm=Range.fixed(length), woc_mm=Range.fixed(woc), surface_speed_m_min=speed,
                chipload_mm=chip, adaptive=True, radial_chip_thinning=True,
                max_deflection_mm=tool.max_deflection_mm * strategy.resolved_deflection_scale,
                max_cutting_force_n=max_cutting_force_n,
            ),
        )
        best = None
        for fraction in (1.0, 0.75, 0.5, 0.25, 0.0):
            fz = chip.minimum + (chip.maximum - chip.minimum) * fraction
            cut = evaluate_cut(request, surface_speed_m_min=speed.maximum, chipload_mm=fz, woc_mm=woc, doc_mm=length)
            if cut.valid:
                best = cut
                break
            best = best or cut
        last = (passes, per_pass, angle, woc, best)
        if best.valid:
            break
    passes, per_pass, angle, woc, cut = last
    circular = planar_circular_feed(
        feed_mm_min=cut.feed_mm_min if cut.feed_mm_min > 0 else 1e-9, input_reference="contour",
        contour_diameter_mm=major_diameter_mm, cutter_diameter_mm=tool.diameter_mm,
        side="internal" if internal else "external", max_feed_mm_min=machine.max_feed_mm_min,
    )
    violations = dict(cut.violations)
    if not circular.within_feed_limit:
        violations["feed_max"] = circular.tool_center_feed_mm_min / machine.max_feed_mm_min - 1.0
    warnings = list(warnings) + list(cut.warnings) + [
        "Feed is converted to the tool-centre path; confirm whether your CAM/controller expects centre or contour feed.",
    ]
    return ThreadMillResult(
        rpm=cut.rpm, surface_speed_m_min=cut.surface_speed_m_min,
        feed_per_tooth_mm=cut.feed_diagnostics.feed_per_tooth_mm if cut.feed_diagnostics else 0.0,
        contour_feed_mm_min=circular.contour_feed_mm_min, tool_center_feed_mm_min=circular.tool_center_feed_mm_min,
        radial_passes=passes, radial_depth_per_pass_mm=per_pass, engagement_angle_deg=angle,
        equivalent_woc_mm=woc, deflection_mm=cut.deflection_mm, power_kw=cut.power_kw, torque_nm=cut.torque_nm,
        valid=not violations, violations=violations, warnings=warnings,
        constraint_utilization=dict(cut.constraint_utilization), peak_cutting_force_n=cut.peak_cutting_force_n,
    )
