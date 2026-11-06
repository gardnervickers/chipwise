from __future__ import annotations

import math
import random
from contextvars import ContextVar
from functools import lru_cache
from itertools import product
from dataclasses import replace

from .models import (
    ROUGHING_DEFLECTION_WARNING_SCALE, CutConstraints, CutResult, FeedDiagnostics, RecommendationRequest, ToolProfile,
)
from .profiles import load_tool_family_profile

TORQUE_CONSTANT = 9549.296585513721
DEFAULT_MODULUS_GPA = {
    "hss": 186.0,
    "carbide": 517.0,
}
# Material unit powers are interpreted at this mean chip thickness (the
# Kienzle/Sandvik convention puts typical tabulated kc near hm = 0.1 mm).
REFERENCE_CHIP_THICKNESS_MM = 0.1
# Below roughly the cutting-edge radius the power law no longer describes
# cutting (the edge rubs); cap the correction there and warn separately.
MIN_KIENZLE_CHIP_THICKNESS_MM = 0.02
# Machinery's Handbook tool-wear factor W is roughly 1.1-1.3 for end milling;
# size machine limits for a tool part-way through its life.
TOOL_WEAR_POWER_FACTOR = 1.25
# Flutes remove core material; the second moment of a fluted section is close
# to that of a solid rod at about 80% of the cutter diameter.
FLUTED_CORE_DIAMETER_RATIO = 0.8
# Radial force is typically 30-50% of tangential force in end milling.
RADIAL_TO_TANGENTIAL_FORCE_RATIO = 0.4
# Resultant of the tangential and radial forces, per unit of tangential force.
RESULTANT_FORCE_FACTOR = math.hypot(1.0, RADIAL_TO_TANGENTIAL_FORCE_RATIO)
DEFAULT_DRILL_POINT_ANGLE_DEG = 118.0
# Roughing breakage limit: 25% of a typical transverse rupture strength
# (micrograin carbide ~3500 MPa, HSS ~3000 MPa), leaving margin for fatigue,
# stress concentration at the flute root and interrupted-cut impact.
ALLOWABLE_BENDING_STRESS_MPA = {"carbide": 875.0, "hss": 750.0}


class _SearchCache:
    """What stays the same while recommend_cut searches one request.

    A search evaluates thousands of cuts. While it runs, the tool family's
    geometry is looked up once instead of finding and checking the profile
    file on every evaluation, and each request's fixed values (_Fixed) are
    worked out once instead of on every evaluation.
    """

    __slots__ = ("geometry", "fixed")

    def __init__(self) -> None:
        self.geometry: dict[str, str] = {}
        # id(request) -> (request, its fixed values); holding the request keeps its id from being reused.
        self.fixed: dict[int, tuple[RecommendationRequest, _Fixed]] = {}


_SEARCH: ContextVar[_SearchCache | None] = ContextVar("_SEARCH", default=None)


class NoValidCutError(RuntimeError):
    def __init__(self, message: str, best_attempt: CutResult | None = None) -> None:
        if best_attempt is not None and best_attempt.violations:
            failures = ", ".join(sorted(best_attempt.violations))
            message += f"; closest evaluated candidate violates: {failures}"
            if "torque_max" in best_attempt.violations:
                message += (
                    f" (torque {best_attempt.torque_nm:.3f} N m required, "
                    f"{best_attempt.available_torque_nm:.3f} N m available)"
                )
        super().__init__(message)
        self.best_attempt = best_attempt


def evaluate_cut(
    request: RecommendationRequest,
    *,
    surface_speed_m_min: float,
    chipload_mm: float,
    woc_mm: float,
    doc_mm: float,
) -> CutResult:
    return _evaluate(request, _fixed_values(request), surface_speed_m_min, chipload_mm, woc_mm, doc_mm, True)


class _Fixed:
    """What evaluate_cut works out from the request alone, the same for every cut.

    A search builds this once per request (see _fixed_values); an evaluation
    outside a search builds it each time. When the request is refused
    (invalid or input_error), the remaining values are not set or used.
    """

    __slots__ = (
        "tool", "geometry", "drill_like", "invalid", "input_error", "radius_mm", "radial_enabled",
        "drill_ring_mm2", "lips", "sin_half_point", "lip_length_mm", "tan_helix", "modulus_n_mm2", "beam",
        "chip_exponent", "helix_unit_power", "energy_factor", "stress_limit", "peak_flutes", "deflection_limit",
    )

    def __init__(self, request: RecommendationRequest) -> None:
        tool = self.tool = _normalized_tool(request.tool)
        self.geometry = _family_geometry(tool.family)
        drill_like = self.drill_like = self.geometry == "drill"
        self.input_error = None
        # Reject malformed angles instead of allowing a nonphysical load estimate
        # to pass the upper-bound power/torque constraints. Zero is a valid helix.
        if not math.isfinite(tool.helix_angle_deg) or not 0.0 <= tool.helix_angle_deg < 90.0:
            self.invalid = "helix_angle"
            return
        unit_power = request.material.unit_power_kw_per_cm3_min
        if not math.isfinite(unit_power) or unit_power <= 0:
            self.invalid = "unit_power"
            return
        self.invalid = None
        self.input_error = _input_error(request)
        if self.input_error:
            return
        constraints, material = request.constraints, request.material
        radius_mm = self.radius_mm = tool.diameter_mm / 2.0
        self.radial_enabled = not drill_like and (
            constraints.adaptive
            if constraints.radial_chip_thinning is None
            else constraints.radial_chip_thinning
        )
        if drill_like:
            pilot_radius_mm = (constraints.pilot_diameter_mm or 0.0) / 2.0
            self.drill_ring_mm2 = radius_mm**2 - pilot_radius_mm**2
            self.lips = max(tool.flutes, 1)
            self.sin_half_point = math.sin(math.radians((tool.included_angle_deg or DEFAULT_DRILL_POINT_ANGLE_DEG) / 2.0))
            self.lip_length_mm = radius_mm - pilot_radius_mm
        else:
            self.tan_helix = math.tan(math.radians(tool.helix_angle_deg))
            self.modulus_n_mm2 = tool.modulus_gpa * 1000.0
            self.beam = _Cantilever(tool)
            self.peak_flutes = max(int(tool.flutes), 1)
        self.chip_exponent = material.chip_thickness_exponent
        helix_adjustment = 1.0 if drill_like else 1.0 - (0.01 * (tool.helix_angle_deg - 14.0))
        # The first factor of the unit power product, so the product keeps its order.
        self.helix_unit_power = material.unit_power_kw_per_cm3_min * helix_adjustment
        self.energy_factor = request.machine.energy_factor(material.name)
        self.stress_limit = _stress_limit(request, tool)
        self.deflection_limit = _deflection_limit(constraints, tool)


def _fixed_values(request: RecommendationRequest) -> _Fixed:
    search = _SEARCH.get()
    if search is None:
        return _Fixed(request)
    entry = search.fixed.get(id(request))
    if entry is None or entry[0] is not request:
        entry = search.fixed[id(request)] = (request, _Fixed(request))
    return entry[1]


def _evaluate(
    request: RecommendationRequest,
    fixed: _Fixed,
    surface_speed_m_min: float,
    chipload_mm: float,
    woc_mm: float,
    doc_mm: float,
    full: bool,
) -> CutResult | tuple[bool, float]:
    """evaluate_cut's calculation.

    With full False it stops once the violations are known and returns only
    (valid, score), which is all the search compares across its thousands of
    evaluations; recommend_cut then evaluates the cuts it keeps in full. Both
    run the same arithmetic in the same order, so they agree exactly.
    """
    if fixed.invalid is not None:
        return _invalid(full, surface_speed_m_min, chipload_mm, woc_mm, doc_mm, fixed.invalid)
    error = fixed.input_error
    if not math.isfinite(surface_speed_m_min) or surface_speed_m_min <= 0:
        error = "surface_speed_m_min"
    elif not math.isfinite(chipload_mm) or chipload_mm <= 0:
        error = "chipload_mm"
    elif not math.isfinite(woc_mm) or woc_mm <= 0:
        error = "woc_mm"
    elif not math.isfinite(doc_mm) or doc_mm <= 0:
        error = "doc_mm"
    if error:
        return _invalid(full, surface_speed_m_min, chipload_mm, woc_mm, doc_mm, error)

    tool = fixed.tool
    machine = request.machine
    constraints = request.constraints
    drill_like = fixed.drill_like
    radius_mm = fixed.radius_mm
    if radius_mm <= 0 or surface_speed_m_min <= 0:
        return _invalid(full, surface_speed_m_min, chipload_mm, woc_mm, doc_mm, "geometry")

    effective_diameter_mm, axial_factor = _engaged_geometry(tool, fixed.geometry, doc_mm)
    if effective_diameter_mm <= 0 or axial_factor <= 0:
        return _invalid(full, surface_speed_m_min, chipload_mm, woc_mm, doc_mm, "effective_diameter")

    radial_enabled = fixed.radial_enabled
    # Geometric radial thinning sin(phi_e) below half-diameter engagement,
    # applied to the feed only when compensation is enabled.
    radial_geometry = (
        1.0
        if (drill_like or woc_mm >= effective_diameter_mm / 2.0)
        else min(1.0, math.sqrt(max(0.0, 1.0 - ((1.0 - ((2.0 * woc_mm) / effective_diameter_mm)) ** 2))))
    )
    radial_factor = radial_geometry if radial_enabled else 1.0
    feed_factor = axial_factor * radial_factor
    if feed_factor <= 0:
        return _invalid(full, surface_speed_m_min, chipload_mm, woc_mm, doc_mm, "feed_factor")

    tool_engagement_angle = (
        180.0
        if drill_like
        else math.degrees(math.acos(max(-1.0, min(1.0, 1.0 - (min(woc_mm, tool.diameter_mm) / radius_mm)))))
    )
    rpm = (surface_speed_m_min * 1000.0) / (math.pi * effective_diameter_mm)
    # A speed held at the spindle's limit converts back to an RPM a rounding
    # error past it, which the limit check would refuse.
    for limit_rpm in (machine.min_rpm, machine.max_rpm):
        if math.isclose(rpm, limit_rpm, rel_tol=1e-9):
            rpm = limit_rpm

    adjusted_chipload_mm = chipload_mm / feed_factor
    if drill_like:
        feed_mm_min = adjusted_chipload_mm * rpm
        plunge_mm_min = feed_mm_min * constraints.plunge_rate_scale
        # Axial drilling removes a circular cross section, independent of hole
        # depth, or the ring outside a pilot hole. Without point geometry this
        # is a full-engagement load estimate (an upper bound on removal rate
        # during entry and spot drilling).
        mrr_cm3_min = (feed_mm_min * math.pi * fixed.drill_ring_mm2) / 1000.0
        max_chip_mm = adjusted_chipload_mm / fixed.lips * fixed.sin_half_point
        mean_chip_mm = max_chip_mm
    else:
        feed_mm_min = adjusted_chipload_mm * tool.flutes * rpm
        plunge_mm_min = rpm * chipload_mm * constraints.plunge_rate_scale
        mrr_cm3_min = (feed_mm_min * woc_mm * doc_mm) / 1000.0
        engagement_rad = math.radians(tool_engagement_angle)
        actual_feed_per_tooth = adjusted_chipload_mm * axial_factor
        max_chip_mm = actual_feed_per_tooth * (math.sin(engagement_rad) if engagement_rad < math.pi / 2 else 1.0)
        mean_chip_mm = actual_feed_per_tooth * (1.0 - math.cos(engagement_rad)) / engagement_rad

    # Kienzle-style chip-thickness correction: thin chips cost more energy per
    # unit volume. Never reduce below the tabulated value for thick chips.
    chip_factor = max(
        1.0, (REFERENCE_CHIP_THICKNESS_MM / max(mean_chip_mm, MIN_KIENZLE_CHIP_THICKNESS_MM)) ** fixed.chip_exponent
    )
    unit_power_kw_per_cm3 = fixed.helix_unit_power * chip_factor * TOOL_WEAR_POWER_FACTOR * fixed.energy_factor
    power_kw = mrr_cm3_min * unit_power_kw_per_cm3

    torque_nm = (power_kw * TORQUE_CONSTANT) / rpm
    available_torque_nm, spindle_power_kw, spindle_range, range_gap = _spindle_capability(machine, rpm)
    cutting_force_n = (60000.0 * power_kw) / surface_speed_m_min

    stress_limit = fixed.stress_limit
    thrust_force_n = None
    if drill_like:
        deflection_mm = 0.0
        bending_stress_mpa = 0.0
        peak_force_n = cutting_force_n
        # Sandvik feed-force estimate: Ff ~= 0.5 * kc * (D/2) * fn * sin(kappa),
        # with the lips cutting only outside a pilot hole.
        specific_force_n_mm2 = unit_power_kw_per_cm3 * 60000.0
        thrust_force_n = (0.5 * specific_force_n_mm2 * fixed.lip_length_mm * adjusted_chipload_mm
                          * fixed.sin_half_point)
    else:
        lag_rad = 2.0 * doc_mm * fixed.tan_helix / effective_diameter_mm
        # Engagement rounded to whole degrees and lag to even ones, so few distinct ratios are computed.
        peak_ratio = _peak_ratio_cached(fixed.peak_flutes, round(tool_engagement_angle),
                                        round(math.degrees(lag_rad) / 2.0) * 2)
        peak_force_n = cutting_force_n * peak_ratio * RESULTANT_FORCE_FACTOR
        load_from_tip_mm = doc_mm / 2.0
        # The tool's bending, as _tip_deflection_mm works it out, and the holder's.
        deflection_mm = (peak_force_n / fixed.modulus_n_mm2 * fixed.beam.compliance(load_from_tip_mm)
                         + peak_force_n * machine.holder_compliance_um_per_n / 1000.0)
        # Bending stress only limits the cut with a stress limit; the full result always reports it.
        bending_stress_mpa = (fixed.beam.bending_stress_mpa(peak_force_n, load_from_tip_mm)
                              if full or stress_limit is not None else 0.0)
    effective_power_limit_kw = spindle_power_kw * machine.power_scale

    violations = _collect_violations(
        machine, constraints, tool, fixed.deflection_limit, rpm, feed_mm_min, power_kw, effective_power_limit_kw,
        torque_nm, available_torque_nm, deflection_mm, surface_speed_m_min, chipload_mm, woc_mm, doc_mm,
    )
    if constraints.max_cutting_force_n is not None and cutting_force_n > constraints.max_cutting_force_n:
        violations["cutting_force_max"] = (cutting_force_n - constraints.max_cutting_force_n) / constraints.max_cutting_force_n
    if stress_limit is not None and not drill_like and bending_stress_mpa > stress_limit:
        violations["bending_stress_max"] = (bending_stress_mpa - stress_limit) / stress_limit
    if thrust_force_n is not None and machine.max_thrust_n is not None and thrust_force_n > machine.max_thrust_n:
        violations["thrust_max"] = (thrust_force_n - machine.max_thrust_n) / machine.max_thrust_n
    if range_gap:
        violations["rpm_range_gap"] = range_gap

    if full or constraints.max_cusp_height_mm is not None or constraints.min_relative_tool_life is not None:
        surface = _surface_diagnostics(
            tool=tool, drill_like=drill_like, effective_diameter_mm=effective_diameter_mm,
            feed_per_tooth_mm=None if drill_like else adjusted_chipload_mm * axial_factor,
            woc_mm=woc_mm, surface_speed_m_min=surface_speed_m_min,
            speed_floor_m_min=constraints.surface_speed_m_min.minimum,
            feed_mm_min=feed_mm_min, machine=machine,
        )
        cusp = surface.get("max_cusp_height_mm")
        if constraints.max_cusp_height_mm is not None and cusp is not None and cusp > constraints.max_cusp_height_mm:
            violations["cusp_max"] = (cusp - constraints.max_cusp_height_mm) / constraints.max_cusp_height_mm
        life = surface["relative_tool_life"]
        if constraints.min_relative_tool_life is not None and life < constraints.min_relative_tool_life:
            violations["tool_life_min"] = (constraints.min_relative_tool_life - life) / constraints.min_relative_tool_life

    valid = not violations
    score = -mrr_cm3_min if valid else 1.0 + sum(violations.values())
    if not full:
        return valid, score

    constraint_utilization = _constraint_utilization(
        request=request,
        rpm=rpm,
        feed_mm_min=feed_mm_min,
        power_kw=power_kw,
        effective_power_limit_kw=effective_power_limit_kw,
        torque_nm=torque_nm,
        available_torque_nm=available_torque_nm,
        deflection_mm=deflection_mm,
        tool=tool,
    )
    if constraints.max_cutting_force_n is not None:
        constraint_utilization["cutting_force"] = cutting_force_n / constraints.max_cutting_force_n
    if stress_limit is not None and not drill_like:
        constraint_utilization["bending_stress"] = bending_stress_mpa / stress_limit
    if thrust_force_n is not None and machine.max_thrust_n is not None:
        constraint_utilization["thrust"] = thrust_force_n / machine.max_thrust_n
    if constraints.max_cusp_height_mm is not None and cusp is not None:
        constraint_utilization["cusp"] = cusp / constraints.max_cusp_height_mm
    if constraints.min_relative_tool_life is not None:
        constraint_utilization["tool_life"] = constraints.min_relative_tool_life / max(life, 1e-12)

    warnings: list[str] = []
    radius_needed = surface.get("min_full_feed_arc_radius_mm")
    if radius_needed is not None and radius_needed > tool.diameter_mm:
        warnings.append(
            f"At {machine.max_accel_mm_s2:.0f} mm/s^2 the machine holds {feed_mm_min:.0f} mm/min only on arcs of "
            f"radius >= {radius_needed:.1f} mm; tighter corners and adaptive arcs will run slower than programmed."
        )
    if (constraints.deflection_policy == "report" and not drill_like
            and deflection_mm > ROUGHING_DEFLECTION_WARNING_SCALE * tool.max_deflection_mm):
        cap = constraints.max_deflection_mm
        warnings.append(
            f"The tool deflects about {deflection_mm:.3f} mm, {deflection_mm / tool.max_deflection_mm:.1f}x its "
            f"{tool.max_deflection_mm:.3f} mm limit"
            + (f" (roughing allows up to {cap:.3f} mm)" if cap is not None else "")
            + ". Leave at least that much stock for finishing, and reduce stepdown or engagement "
            "if the tool chatters."
        )
    if not drill_like and max_chip_mm < constraints.chipload_mm.minimum * (1.0 - 1e-9):
        warnings.append(
            f"Actual maximum chip thickness {max_chip_mm:.4f} mm is below the chipload range minimum "
            f"{constraints.chipload_mm.minimum:.4f} mm at this stepover; the cutter may rub. "
            "Enable radial chip thinning, increase stepover, or confirm CAM corrects the feed."
        )
    limiting_constraints = [
        name for name, _ratio in sorted(constraint_utilization.items(), key=lambda item: item[1], reverse=True)[:3]
    ]

    return CutResult(
        rpm=rpm,
        feed_mm_min=feed_mm_min,
        plunge_mm_min=plunge_mm_min,
        doc_mm=doc_mm,
        woc_mm=woc_mm,
        surface_speed_m_min=surface_speed_m_min,
        chipload_mm=chipload_mm,
        adjusted_chipload_mm=adjusted_chipload_mm,
        mrr_cm3_min=mrr_cm3_min,
        power_kw=power_kw,
        torque_nm=torque_nm,
        available_torque_nm=available_torque_nm,
        cutting_force_n=cutting_force_n,
        deflection_mm=deflection_mm,
        effective_diameter_mm=effective_diameter_mm,
        tool_engagement_angle_deg=tool_engagement_angle,
        axial_chip_thinning_factor=axial_factor,
        radial_chip_thinning_factor=radial_factor,
        feed_correction_factor=feed_factor,
        valid=valid,
        violations=violations,
        constraint_utilization=constraint_utilization,
        limiting_constraints=limiting_constraints,
        score=score,
        feed_diagnostics=FeedDiagnostics(
            feed_per_revolution_mm=feed_mm_min / rpm,
            feed_per_tooth_mm=None if drill_like else feed_mm_min / (rpm * tool.flutes),
            radial_chip_thinning_enabled=radial_enabled,
            radial_feed_multiplier=1.0 / radial_factor,
            axial_feed_multiplier=1.0 / axial_factor,
            max_chip_thickness_mm=max_chip_mm,
            mean_chip_thickness_mm=mean_chip_mm,
        ),
        peak_cutting_force_n=peak_force_n,
        bending_stress_mpa=bending_stress_mpa,
        specific_cutting_energy_kw_per_cm3_min=unit_power_kw_per_cm3,
        thrust_force_n=thrust_force_n,
        warnings=warnings,
        spindle_range=spindle_range,
        surface_diagnostics=surface,
    )


def _invalid(full: bool, surface_speed_m_min: float, chipload_mm: float, woc_mm: float, doc_mm: float,
             key: str) -> CutResult | tuple[bool, float]:
    """A cut refused before the load model: the full result, or (valid, score) as the full result scores it."""
    if full:
        return _invalid_result(surface_speed_m_min, chipload_mm, woc_mm, doc_mm, key, 1.0)
    return False, 1.0 + 1.0


def _score(request: RecommendationRequest, fixed: _Fixed, point: dict[str, float]) -> tuple[bool, float]:
    """(valid, score) of evaluate_cut(request, **point), without building the result."""
    return _evaluate(request, fixed, point["surface_speed_m_min"], point["chipload_mm"], point["woc_mm"],
                     point["doc_mm"], False)


def _family_geometry(family_name: str) -> str:
    search = _SEARCH.get()
    if search is None:
        return load_tool_family_profile(family_name).geometry
    memo = search.geometry
    if family_name not in memo:
        memo[family_name] = load_tool_family_profile(family_name).geometry
    return memo[family_name]


# A search scores every start, boundary and random, then the simplex refines only this many valid ones,
# those removing the most material, and finally polishes the best cut so far. Simplex runs are nearly all
# of a search's work, and most of them end at the same answer. Over 693 palette, recipe, CLI and sweep
# searches, refining 12 starts and polishing ran about 4.5x faster than refining all of them (20 to 70):
# 476 results were unchanged, 173 removed more material (up to 5%) and 44 less (median 0.001%, worst 1%).
# Every start is still scored, so a search finds a valid cut whenever one did.
REFINED_STARTS = 12
# Polishing restarts the simplex from the best cut while that improves it, at most this many times: a run
# that hits its iteration limit, or stalls against a limit such as deflection, can stop short of the best
# cut nearby. Searches above used at most 14.
POLISH_ROUNDS = 20


def recommend_cut(request: RecommendationRequest) -> CutResult:
    token = _SEARCH.set(_SearchCache())
    try:
        return _search(request)
    finally:
        _SEARCH.reset(token)


def _search(request: RecommendationRequest) -> CutResult:
    error = _input_error(request)
    if error:
        raise NoValidCutError(
            f"invalid input: {error}",
            _invalid_result(**_fixed_point(request.constraints), key=error, penalty=1.0),
        )
    if request.workholding_mode != "normal":
        return _recommend_workholding(request)
    rng = random.Random(request.seed)
    active_variables = _active_variables(request.constraints)
    fixed_point = _fixed_point(request.constraints)

    if not active_variables:
        result = evaluate_cut(request, **fixed_point)
        if not result.valid:
            raise NoValidCutError("fixed inputs do not satisfy machine constraints", result)
        return _explain_recommendation(request, result)

    # Cuts are compared by score; only the two kept, the valid one removing the
    # most and the invalid one closest to valid, are evaluated in full.
    fixed = _fixed_values(request)
    best_point: dict[str, float] | None = None
    best_mrr = 0.0
    invalid_point: dict[str, float] | None = None
    invalid_score = 0.0

    def starts():
        yield from _boundary_starts(request)
        for _ in range(request.restarts):
            yield _sample_valid_start(request, rng)

    valid_starts = []
    for start in starts():
        if start is None:
            continue
        valid, score = _score(request, fixed, start)
        if not valid:
            if invalid_point is None or score < invalid_score:
                invalid_point, invalid_score = start, score
            continue
        # Keep the feasible seed even if numerical optimization fails to improve it.
        # A valid cut's score is minus its removal rate.
        if best_point is None or -score > best_mrr:
            best_point, best_mrr = start, -score
        valid_starts.append((score, len(valid_starts), start))

    # Refine the most promising starts, in the order they came, then polish: see REFINED_STARTS.
    refined = sorted(sorted(valid_starts)[:REFINED_STARTS], key=lambda entry: entry[1])
    for _score_value, _order, start in refined:
        vector = [start[name] for name in active_variables]
        _amoeba(active_variables, vector, request, fixed_point)
        candidate = _vector_point(active_variables, vector, fixed_point)
        valid, score = _score(request, fixed, candidate)
        if valid and (best_point is None or -score > best_mrr):
            best_point, best_mrr = candidate, -score
        if not valid and (invalid_point is None or score < invalid_score):
            invalid_point, invalid_score = candidate, score

    if best_point is not None:
        for _ in range(POLISH_ROUNDS):
            vector = [best_point[name] for name in active_variables]
            _amoeba(active_variables, vector, request, fixed_point)
            candidate = _vector_point(active_variables, vector, fixed_point)
            valid, score = _score(request, fixed, candidate)
            if not (valid and -score > best_mrr):
                break
            best_point, best_mrr = candidate, -score

    if best_point is None:
        midpoint = _vector_point(
            active_variables,
            [_range_for_name(request.constraints, name).midpoint for name in active_variables],
            fixed_point,
        )
        if invalid_point is None or _score(request, fixed, midpoint)[1] < invalid_score:
            invalid_point = midpoint
        raise NoValidCutError("no valid cut found for the requested machine/tool/material envelope",
                              evaluate_cut(request, **invalid_point))

    return _explain_recommendation(request, evaluate_cut(request, **best_point))


def _input_error(request: RecommendationRequest) -> str | None:
    if request.workholding_mode not in ("normal", "gentle", "very_gentle"):
        return "workholding_mode must be normal, gentle or very_gentle"
    force_limit = request.constraints.max_cutting_force_n
    if force_limit is not None and (isinstance(force_limit, bool) or not math.isfinite(force_limit) or force_limit <= 0):
        return "max_cutting_force_n must be finite and positive"
    for name in ("max_cusp_height_mm", "min_relative_tool_life"):
        value = getattr(request.constraints, name)
        if value is not None and (isinstance(value, bool) or not math.isfinite(value) or value <= 0):
            return f"{name} must be finite and positive"
    if request.constraints.deflection_policy not in ("limit", "report"):
        return "deflection_policy must be limit or report"
    stress = request.constraints.max_bending_stress_mpa
    if stress is not None and (isinstance(stress, bool) or not math.isfinite(stress) or stress <= 0):
        return "max_bending_stress_mpa must be finite and positive"
    if request.constraints.min_relative_tool_life is not None and request.constraints.min_relative_tool_life > 1:
        return "min_relative_tool_life must not exceed 1"
    if request.constraints.radial_chip_thinning is not None and type(request.constraints.radial_chip_thinning) is not bool:
        return "radial_chip_thinning must be a boolean or None"
    pilot = request.constraints.pilot_diameter_mm
    if pilot is not None:
        if isinstance(pilot, bool) or not math.isfinite(pilot) or pilot <= 0:
            return "pilot_diameter_mm must be finite and positive"
        if request.tool.family != "drill":
            return "pilot_diameter_mm is for twist drills"
        if pilot >= request.tool.diameter_mm:
            return "pilot_diameter_mm must be smaller than the drill"
    for name in ("surface_speed_m_min", "chipload_mm", "woc_mm", "doc_mm"):
        bounds = getattr(request.constraints, name)
        if any(not math.isfinite(v) or v <= 0 for v in (bounds.minimum, bounds.maximum)):
            return name
    for prefix, obj, names in (
        ("tool", request.tool, ("diameter_mm", "flutes", "stickout_mm", "max_deflection_mm")),
        ("machine", request.machine, ("min_rpm", "max_rpm", "peak_torque_rpm",
                                      "max_feed_mm_min", "spindle_power_kw", "power_scale", "torque_scale")),
        ("constraints", request.constraints, ("plunge_rate_scale",)),
    ):
        for name in names:
            value = getattr(obj, name)
            if not math.isfinite(value) or value <= 0:
                return f"{prefix}.{name}"
    for name, value in (
        ("tool.modulus_gpa", request.tool.modulus_gpa),
        ("tool.flute_length_mm", request.tool.flute_length_mm),
        ("constraints.max_deflection_mm", request.constraints.max_deflection_mm),
    ):
        if value is not None and (not math.isfinite(value) or value <= 0):
            return name
    return None


def _boundary_starts(request: RecommendationRequest):
    """Check deterministic engagement points at the actual spindle-speed bounds.

    This supplements the stochastic search; it is not a global optimality proof.
    Recompute effective diameter per DOC so ballnose RPM limits are respected.
    """
    c, tool, machine = request.constraints, request.tool, request.machine
    def samples(bounds):
        return sorted({bounds.minimum, bounds.midpoint, bounds.maximum})

    doc_high = min(c.doc_mm.maximum, tool.stickout_mm,
                   tool.flute_length_mm or tool.stickout_mm)
    woc_high = min(c.woc_mm.maximum, tool.diameter_mm)
    if doc_high < c.doc_mm.minimum or woc_high < c.woc_mm.minimum:
        return
    docs = {c.doc_mm.minimum, (c.doc_mm.minimum + doc_high) / 2, doc_high}
    widths = {c.woc_mm.minimum, (c.woc_mm.minimum + woc_high) / 2, woc_high}
    if tool.ballnose:
        # Speed/RPM intersections can define a very narrow feasible axial interval.
        # Invert d_eff = 2*sqrt(ap*(D-ap)) on the lower hemisphere.
        radius = tool.diameter_mm / 2
        for speed, rpm in product(samples(c.surface_speed_m_min),
                                  (machine.min_rpm, machine.max_rpm)):
            effective_radius = speed * 1000 / (2 * math.pi * rpm)
            if 0 < effective_radius <= radius:
                depth = effective_radius**2 / (radius + math.sqrt(
                    max(0.0, radius**2 - effective_radius**2)))
                if c.doc_mm.minimum <= depth <= doc_high:
                    docs.add(depth)
        if c.doc_mm.minimum <= radius <= doc_high:
            docs.add(radius)
        knots = sorted(docs)
        docs.update((a + b) / 2 for a, b in zip(knots, knots[1:]))
    geometry = _family_geometry(tool.family)
    for doc, woc, chip in product(sorted(docs), sorted(widths), samples(c.chipload_mm)):
        diameter, _axial = _engaged_geometry(tool, geometry, doc)
        if diameter <= 0:
            continue
        low = max(c.surface_speed_m_min.minimum, machine.min_rpm * math.pi * diameter / 1000)
        high = min(c.surface_speed_m_min.maximum, machine.max_rpm * math.pi * diameter / 1000)
        if low > high:
            continue
        for speed in sorted({low, (low + high) / 2, high}):
            point = dict(surface_speed_m_min=speed, chipload_mm=chip, woc_mm=woc, doc_mm=doc)
            yield point
            if c.max_cutting_force_n is not None and not tool.ballnose:
                trial = evaluate_cut(request, **point)
                if trial.cutting_force_n > c.max_cutting_force_n:
                    # For these constant-diameter cutters force is linear in DOC.
                    depth = doc * c.max_cutting_force_n / trial.cutting_force_n * (1 - 1e-10)
                    if c.doc_mm.minimum <= depth <= doc_high:
                        yield {**point, "doc_mm": depth}


TAYLOR_EXPONENT = {"hss": 0.125, "carbide": 0.25}


def _spindle_capability(machine, rpm: float) -> tuple[float, float, str | None, float]:
    """Return (available torque, spindle power, range name, gap penalty) at rpm.

    Constant torque below each range's peak-torque RPM, constant power above.
    With belt/gear ranges, the range giving the most torque at this RPM wins;
    an RPM inside the machine limits but outside every range is a gap.
    """
    if not machine.speed_ranges:
        return (_torque(machine, rpm, machine.spindle_power_kw, machine.peak_torque_rpm), machine.spindle_power_kw,
                None, 0.0)
    best = None
    for spindle_range in machine.speed_ranges:
        if spindle_range.min_rpm <= rpm <= spindle_range.max_rpm:
            power = spindle_range.spindle_power_kw or machine.spindle_power_kw
            candidate = (_torque(machine, rpm, power, spindle_range.peak_torque_rpm), power, spindle_range.name)
            if best is None or candidate[0] > best[0]:
                best = candidate
    if best is not None:
        return (*best, 0.0)
    nearest = min(machine.speed_ranges, key=lambda r: min(abs(rpm - r.min_rpm), abs(rpm - r.max_rpm)))
    gap = min(abs(rpm - nearest.min_rpm), abs(rpm - nearest.max_rpm)) / max(nearest.max_rpm, 1.0)
    power = nearest.spindle_power_kw or machine.spindle_power_kw
    inside_machine = machine.min_rpm <= rpm <= machine.max_rpm
    return _torque(machine, rpm, power, nearest.peak_torque_rpm), power, nearest.name, (gap if inside_machine else 0.0)


def _torque(machine, rpm: float, power_kw: float, peak_rpm: float) -> float:
    """Constant torque below peak_rpm, constant power above."""
    return min(1.0, peak_rpm / rpm) * (power_kw * TORQUE_CONSTANT / peak_rpm) * machine.torque_scale


def _surface_diagnostics(*, tool: ToolProfile, drill_like: bool, effective_diameter_mm: float,
                         feed_per_tooth_mm: float | None, woc_mm: float, surface_speed_m_min: float,
                         speed_floor_m_min: float, feed_mm_min: float, machine) -> dict:
    """Theoretical finish, Taylor tool-life and acceleration diagnostics.

    Feed-mark height for peripheral milling is fz^2 / (4 D); a ball or corner
    radius leaves stepover scallops r - sqrt(r^2 - (ae/2)^2). Runout, deflection
    and vibration usually dominate real finish; these are geometric lower bounds.
    Relative tool life uses Taylor V T^n = C against the speed-range minimum.
    """
    result: dict = {}
    if not drill_like and feed_per_tooth_mm is not None:
        feed_mark = feed_per_tooth_mm**2 / (4.0 * effective_diameter_mm)
        result["feed_mark_height_mm"] = feed_mark
        corner = tool.diameter_mm / 2.0 if tool.ballnose else (tool.corner_radius_mm or 0.0)
        scallop = None
        if corner > 0 and woc_mm < 2.0 * corner:
            scallop = corner - math.sqrt(max(0.0, corner**2 - (woc_mm / 2.0) ** 2))
        result["stepover_scallop_height_mm"] = scallop
        result["max_cusp_height_mm"] = max(feed_mark, scallop or 0.0)
    exponent = TAYLOR_EXPONENT.get(tool.tool_material.lower(), 0.25)
    result["taylor_exponent"] = exponent
    result["relative_tool_life"] = (min(1.0, speed_floor_m_min / surface_speed_m_min)) ** (1.0 / exponent)
    if machine.max_accel_mm_s2:
        velocity = feed_mm_min / 60.0
        result["min_full_feed_arc_radius_mm"] = velocity**2 / machine.max_accel_mm_s2
    return result


def _engaged_geometry(tool: ToolProfile, geometry: str, doc_mm: float) -> tuple[float, float]:
    """Return (effective cutting diameter, axial chip-thinning factor) at this DOC.

    Ball and corner-radius cutters engage a smaller diameter at depths below the
    radius, with chip thickness reduced by sin of the local lead angle. Chamfer
    mills cut on a cone: diameter grows with depth from the tip, and the edge,
    at half the included angle from the axis, meets the sideways feed at 90
    degrees minus that, so chip thickness is fz x cos(half included angle):
    a steep 60 degree tool cuts nearly like an end mill (0.87), a flat 120
    degree tool more like a face mill (0.5). Missing chamfer geometry falls
    back to the full diameter.
    """
    diameter = tool.diameter_mm
    if geometry == "chamfer" and tool.included_angle_deg:
        half = math.radians(tool.included_angle_deg / 2.0)
        tip = tool.tip_diameter_mm or 0.0
        return min(diameter, tip + 2.0 * doc_mm * math.tan(half)), math.cos(half)
    corner = diameter / 2.0 if tool.ballnose else (tool.corner_radius_mm or 0.0)
    if corner <= 0 or doc_mm >= corner:
        return diameter, 1.0
    local = math.sqrt(max(0.0, corner**2 - (corner - doc_mm) ** 2))
    return diameter - 2.0 * corner + 2.0 * local, min(1.0, local / corner)


# The ratio's inputs are rounded to whole degrees, so a search or a recipe run
# meets a few thousand of them; each costs a fraction of a millisecond.
@lru_cache(maxsize=1 << 16)
def _peak_ratio_cached(flutes: int, engagement_deg: int, lag_deg: int) -> float:
    """Peak / rotation-mean tangential force for straight-edge chip load sin(phi).

    Each helical tooth spans angles [phi - lag, phi] along the axial depth;
    its force per unit depth is the integral of sin over that span inside the
    engaged window [pi - phi_e, pi], divided by the lag (exact, no slicing).
    Long helical engagement smooths the force; light radial engagement with
    few flutes and little lag produces large intermittent peaks.

    The cutter turns through one tooth pitch in 180 steps, summing every
    tooth's force at each step. The loops are written out for speed.
    """
    engagement = math.radians(max(1, min(180, engagement_deg)))
    lag = math.radians(max(0, lag_deg))
    pitch = 2.0 * math.pi / flutes
    start, end = math.pi - engagement, math.pi
    mean = flutes * (1.0 - math.cos(engagement)) / (2.0 * math.pi)
    turn_angle = 2.0 * math.pi
    cos, floor = math.cos, math.floor
    samples = 180
    teeth = [k * pitch for k in range(flutes)]
    totals = []
    for step in range(samples):
        rotation = pitch * step / samples
        forces = []
        if lag < 1e-9:
            for tooth in teeth:
                wrapped = (rotation + tooth) % turn_angle
                forces.append(math.sin(wrapped) if start <= wrapped <= end else 0.0)
        else:
            for tooth in teeth:
                # Leading edge at `angle`; the tooth trails back to `low`.
                angle = rotation + tooth
                low = angle - lag
                total = 0.0
                turn = floor((low - start) / turn_angle)
                offset = turn * turn_angle
                while start + offset <= angle:
                    # The engaged window, one turn on, clipped to the tooth.
                    a = start + offset
                    if not a > low:
                        a = low
                    b = end + offset
                    if not b < angle:
                        b = angle
                    if b > a:
                        total += cos(a - offset) - cos(b - offset)
                    turn += 1
                    offset = turn * turn_angle
                forces.append(total / lag)
        totals.append(sum(forces))
    peak = max(totals)
    return max(1.0, peak / mean) if mean > 0 else 1.0

def _stress_limit(request: RecommendationRequest, tool: ToolProfile) -> float | None:
    constraints = request.constraints
    if constraints.max_bending_stress_mpa is not None:
        return constraints.max_bending_stress_mpa
    if constraints.deflection_policy == "report":
        return ALLOWABLE_BENDING_STRESS_MPA.get(tool.tool_material.lower(), 750.0)
    return None


class _Cantilever:
    """A tool as a stepped cantilever from the holder face to the tip.

    Segments measured from the tip: the fluted length at 80% of the cutting
    diameter, the cutting diameter up to the shoulder length, then the shank
    (SFDM) to the stickout. Built once per tool, as the section sizes do not
    change from cut to cut.
    """

    __slots__ = ("length", "segments", "sections")

    def __init__(self, tool: ToolProfile) -> None:
        length = self.length = tool.stickout_mm
        fluted = min(length, tool.flute_length_mm or length)
        shoulder = min(length, max(fluted, tool.shoulder_length_mm or fluted))
        shank = tool.shank_diameter_mm or tool.diameter_mm
        # Deflection segments in holder coordinates (x = 0 at the holder face),
        # each with its second moment of area.
        self.segments = tuple(
            (start, end, math.pi * diameter**4 / 64.0)
            for start, end, diameter in (
                (0.0, length - shoulder, shank),
                (length - shoulder, length - fluted, tool.diameter_mm),
                (length - fluted, length, FLUTED_CORE_DIAMETER_RATIO * tool.diameter_mm),
            )
        )
        # Stress sections by distance from the tip: the fluted root (80% core),
        # the shoulder and the holder face, each with pi d^3.
        self.sections = tuple(
            (distance, math.pi * diameter**3)
            for distance, diameter in ((fluted, FLUTED_CORE_DIAMETER_RATIO * tool.diameter_mm),
                                       (shoulder, tool.diameter_mm), (length, shank))
        )

    def compliance(self, load_from_tip_mm: float) -> float:
        """integral_0^a (a - x)(L - x) / I(x) dx, the load at a = L - load_from_tip_mm."""
        length = self.length
        load = length - min(max(load_from_tip_mm, 0.0), length)
        # The integral's antiderivative at x is load * length * x - (load + length) * x**2 / 2 + x**3 / 3.
        times, plus = load * length, load + length
        compliance = 0.0
        for start, end, inertia in self.segments:
            end = min(end, load)
            if end > start:
                compliance += ((times * end - plus * end**2 / 2.0 + end**3 / 3.0)
                               - (times * start - plus * start**2 / 2.0 + start**3 / 3.0)) / inertia
        return compliance

    def bending_stress_mpa(self, force_n: float, load_from_tip_mm: float) -> float:
        load = min(max(load_from_tip_mm, 0.0), self.length)
        worst = 0.0
        for distance, section in self.sections:
            arm = distance - load
            if arm > 0:
                worst = max(worst, force_n * arm * 32.0 / section)
        return worst


def _max_bending_stress_mpa(tool: ToolProfile, force_n: float, load_from_tip_mm: float = 0.0) -> float:
    """Peak bending stress M c / I at the weakest section of a stepped tool.

    Checked at the fluted root (80% core), the shoulder and the holder face,
    with the load at load_from_tip_mm. Sections between the load and the tip
    carry no moment.
    """
    return _Cantilever(tool).bending_stress_mpa(force_n, load_from_tip_mm)


def _tip_deflection_mm(tool: ToolProfile, force_n: float, load_from_tip_mm: float = 0.0) -> float:
    """Tip deflection of a stepped cantilever under a point load.

    Segments measured from the tip: the fluted length at 80% of the cutting
    diameter, the cutting diameter up to the shoulder length, then the shank
    (SFDM) to the stickout. The load sits load_from_tip_mm from the tip (the
    centroid of the engaged flute length). With x measured from the holder and
    the load at a = L - c: delta = (F/E) * integral_0^a (a - x)(L - x) / I(x) dx.
    Holder and collet compliance is not included here; evaluate_cut adds the
    machine's measured holder_compliance_um_per_n.
    """
    modulus_n_mm2 = tool.modulus_gpa * 1000.0
    return force_n / modulus_n_mm2 * _Cantilever(tool).compliance(load_from_tip_mm)

def _normalized_tool(tool: ToolProfile) -> ToolProfile:
    if tool.modulus_gpa is not None:
        return tool
    return replace(tool, modulus_gpa=DEFAULT_MODULUS_GPA[tool.tool_material.lower()])


def _collect_violations(
    machine,
    constraints: CutConstraints,
    tool: ToolProfile,
    max_deflection: float | None,
    rpm: float,
    feed_mm_min: float,
    power_kw: float,
    effective_power_limit_kw: float,
    torque_nm: float,
    available_torque_nm: float,
    deflection_mm: float,
    surface_speed_m_min: float,
    chipload_mm: float,
    woc_mm: float,
    doc_mm: float,
) -> dict[str, float]:
    """Each broken limit and how far past it the cut is, in a fixed order (the score sums them).

    Positional and written out, as every cut a search tries comes through here.
    """
    violations: dict[str, float] = {}

    speeds = constraints.surface_speed_m_min
    if surface_speed_m_min < speeds.minimum:
        violations["surface_speed_m_min_min"] = (speeds.minimum - surface_speed_m_min) / max(speeds.minimum, 1.0)
    if surface_speed_m_min > speeds.maximum:
        violations["surface_speed_m_min_max"] = (surface_speed_m_min - speeds.maximum) / max(speeds.maximum, 1.0)
    chiploads = constraints.chipload_mm
    if chipload_mm < chiploads.minimum:
        violations["chipload_mm_min"] = (chiploads.minimum - chipload_mm) / max(chiploads.minimum, 1.0)
    if chipload_mm > chiploads.maximum:
        violations["chipload_mm_max"] = (chipload_mm - chiploads.maximum) / max(chiploads.maximum, 1.0)
    depths = constraints.doc_mm
    if doc_mm < depths.minimum:
        violations["doc_mm_min"] = (depths.minimum - doc_mm) / max(depths.minimum, 1.0)
    if doc_mm > depths.maximum:
        violations["doc_mm_max"] = (doc_mm - depths.maximum) / max(depths.maximum, 1.0)
    widths = constraints.woc_mm
    if woc_mm < widths.minimum:
        violations["woc_mm_min"] = (widths.minimum - woc_mm) / max(widths.minimum, 1.0)
    if woc_mm > widths.maximum:
        violations["woc_mm_max"] = (woc_mm - widths.maximum) / max(widths.maximum, 1.0)

    if rpm < machine.min_rpm:
        violations["rpm_min"] = (machine.min_rpm - rpm) / max(machine.min_rpm, 1.0)
    if rpm > machine.max_rpm:
        violations["rpm_max"] = (rpm - machine.max_rpm) / max(machine.max_rpm, 1.0)
    if feed_mm_min > machine.max_feed_mm_min:
        violations["feed_max"] = (feed_mm_min - machine.max_feed_mm_min) / max(machine.max_feed_mm_min, 1.0)
    if power_kw > effective_power_limit_kw:
        violations["power_max"] = (power_kw - effective_power_limit_kw) / max(effective_power_limit_kw, 1.0)
    if torque_nm > available_torque_nm:
        violations["torque_max"] = (torque_nm - available_torque_nm) / max(available_torque_nm, 1.0)

    if max_deflection is not None and deflection_mm > max_deflection:
        violations["deflection_max"] = (deflection_mm - max_deflection) / max(max_deflection, 1e-6)

    if woc_mm > tool.diameter_mm:
        violations["woc_vs_tool"] = (woc_mm - tool.diameter_mm) / max(tool.diameter_mm, 1.0)
    if doc_mm > tool.stickout_mm:
        violations["doc_vs_stickout"] = (doc_mm - tool.stickout_mm) / max(tool.stickout_mm, 1.0)
    if tool.flute_length_mm is not None and doc_mm > tool.flute_length_mm:
        violations["doc_vs_flute_length"] = (doc_mm - tool.flute_length_mm) / max(tool.flute_length_mm, 1.0)

    return violations


def _constraint_utilization(
    *,
    request: RecommendationRequest,
    rpm: float,
    feed_mm_min: float,
    power_kw: float,
    effective_power_limit_kw: float,
    torque_nm: float,
    available_torque_nm: float,
    deflection_mm: float,
    tool: ToolProfile,
) -> dict[str, float]:
    machine = request.machine
    max_deflection = _deflection_limit(request.constraints, tool)

    utilization = {
        "rpm": max(rpm / max(machine.max_rpm, 1.0), machine.min_rpm / max(rpm, 1.0)),
        "feed": feed_mm_min / max(machine.max_feed_mm_min, 1.0),
        "power": power_kw / max(effective_power_limit_kw, 1e-6),
        "torque": torque_nm / max(available_torque_nm, 1e-6),
    }
    if max_deflection is not None:
        utilization["deflection"] = deflection_mm / max(max_deflection, 1e-6)
    return {name: max(0.0, ratio) for name, ratio in utilization.items()}


def _deflection_limit(constraints: CutConstraints, tool: ToolProfile) -> float | None:
    """The deflection a cut may not exceed, or None.

    "limit" uses the request's max_deflection_mm or the tool's own limit.
    "report" (roughing) uses only a request value: calculate() passes the
    tool's limit times the strategy's deflection_scale, 4 for roughing, while
    a request built without one keeps bending stress as its only load limit.
    """
    if constraints.deflection_policy == "limit":
        return constraints.max_deflection_mm or tool.max_deflection_mm
    return constraints.max_deflection_mm


def _invalid_result(surface_speed_m_min: float, chipload_mm: float, woc_mm: float, doc_mm: float, key: str, penalty: float) -> CutResult:
    return CutResult(
        rpm=0.0,
        feed_mm_min=0.0,
        plunge_mm_min=0.0,
        doc_mm=doc_mm,
        woc_mm=woc_mm,
        surface_speed_m_min=surface_speed_m_min,
        chipload_mm=chipload_mm,
        adjusted_chipload_mm=0.0,
        mrr_cm3_min=0.0,
        power_kw=0.0,
        torque_nm=0.0,
        available_torque_nm=0.0,
        cutting_force_n=0.0,
        deflection_mm=0.0,
        effective_diameter_mm=0.0,
        tool_engagement_angle_deg=0.0,
        axial_chip_thinning_factor=0.0,
        radial_chip_thinning_factor=0.0,
        feed_correction_factor=0.0,
        valid=False,
        violations={key: penalty},
        score=1.0 + penalty,
    )


def _active_variables(constraints: CutConstraints) -> list[str]:
    names = [
        "surface_speed_m_min",
        "chipload_mm",
        "woc_mm",
        "doc_mm",
    ]
    return [name for name in names if getattr(constraints, name).span > 1e-9]


def _fixed_point(constraints: CutConstraints) -> dict[str, float]:
    return {
        "surface_speed_m_min": constraints.surface_speed_m_min.midpoint,
        "chipload_mm": constraints.chipload_mm.midpoint,
        "woc_mm": constraints.woc_mm.midpoint,
        "doc_mm": constraints.doc_mm.midpoint,
    }


def _sample_valid_start(request: RecommendationRequest, rng: random.Random) -> dict[str, float] | None:
    fixed = _fixed_values(request)
    for _ in range(request.initialization_tries):
        point = {
            "surface_speed_m_min": _sample_from_range(request.constraints.surface_speed_m_min, rng),
            "chipload_mm": _sample_from_range(request.constraints.chipload_mm, rng),
            "woc_mm": _sample_from_range(request.constraints.woc_mm, rng),
            "doc_mm": _sample_from_range(request.constraints.doc_mm, rng),
        }
        valid, _score_value = _score(request, fixed, point)
        if valid:
            return point
    return None


def _sample_from_range(value_range, rng: random.Random) -> float:
    if value_range.is_fixed:
        return value_range.minimum
    return value_range.minimum + (rng.random() * value_range.span)


def _amoeba(active_variables: list[str], point: list[float], request: RecommendationRequest, fixed_point: dict[str, float]) -> float:
    dimension = len(active_variables)
    objective = _objective(active_variables, request, fixed_point)
    simplex = _make_simplex(active_variables, point, request)
    fx = [objective(vertex) for vertex in simplex]
    count = 100
    extremes = {"hi": 0, "lo": 0, "nhi": 0}
    while count > 0:
        count -= 1
        _simplex_extremes(dimension, fx, extremes)
        midpoint, line = _simplex_bearings(dimension, simplex, extremes["hi"])
        if _check_tolerance(fx[extremes["hi"]], fx[extremes["lo"]], 1e-5):
            break
        _update_simplex(dimension, simplex, fx, extremes["hi"], midpoint, line, -1.0, objective)
        if fx[extremes["hi"]] < fx[extremes["lo"]]:
            _update_simplex(dimension, simplex, fx, extremes["hi"], midpoint, line, -2.0, objective)
        elif fx[extremes["hi"]] >= fx[extremes["nhi"]]:
            updated = _update_simplex(dimension, simplex, fx, extremes["hi"], midpoint, line, 0.5, objective)
            if updated == 0:
                _contract_simplex(dimension, simplex, fx, extremes["lo"], objective)

    best_index = min(range(len(fx)), key=fx.__getitem__)
    for index, value in enumerate(simplex[best_index]):
        point[index] = value
    return fx[best_index]


def _make_simplex(active_variables: list[str], point: list[float], request: RecommendationRequest) -> list[list[float]]:
    simplex: list[list[float]] = []
    ranges = [_range_for_name(request.constraints, name) for name in active_variables]
    for _ in range(len(active_variables) + 1):
        simplex.append(list(point))
    for index, value_range in enumerate(ranges):
        delta = max(value_range.span / 100.0, max(abs(point[index]), 1.0) * 0.01)
        simplex[index][index] += delta
    return simplex


def _simplex_extremes(dimension: int, fx: list[float], extremes: dict[str, int]) -> None:
    if fx[0] > fx[1]:
        extremes["hi"] = 0
        extremes["lo"] = 1
        extremes["nhi"] = 1
    else:
        extremes["hi"] = 1
        extremes["lo"] = 0
        extremes["nhi"] = 0
    for index in range(2, dimension + 1):
        if fx[index] <= fx[extremes["lo"]]:
            extremes["lo"] = index
        elif fx[index] > fx[extremes["hi"]]:
            extremes["nhi"] = extremes["hi"]
            extremes["hi"] = index
        elif fx[index] > fx[extremes["nhi"]]:
            extremes["nhi"] = index


def _simplex_bearings(dimension: int, simplex: list[list[float]], hi: int) -> tuple[list[float], list[float]]:
    midpoint = [0.0] * dimension
    for row_index, row in enumerate(simplex):
        if row_index == hi:
            continue
        for col_index in range(dimension):
            midpoint[col_index] += row[col_index]
    for col_index in range(dimension):
        midpoint[col_index] /= dimension
    line = [simplex[hi][col_index] - midpoint[col_index] for col_index in range(dimension)]
    return midpoint, line


def _update_simplex(
    dimension: int,
    simplex: list[list[float]],
    fx: list[float],
    idx: int,
    midpoint: list[float],
    line: list[float],
    scale: float,
    objective,
) -> int:
    next_point = [midpoint[index] + (scale * line[index]) for index in range(dimension)]
    new_fx = objective(next_point)
    if new_fx < fx[idx]:
        simplex[idx] = next_point
        fx[idx] = new_fx
        return 1
    return 0


def _contract_simplex(dimension: int, simplex: list[list[float]], fx: list[float], lo: int, objective) -> None:
    for row_index in range(dimension + 1):
        if row_index == lo:
            continue
        simplex[row_index] = [
            (simplex[lo][col_index] + simplex[row_index][col_index]) / 2.0 for col_index in range(dimension)
        ]
        fx[row_index] = objective(simplex[row_index])


def _check_tolerance(fmax: float, fmin: float, tolerance: float) -> bool:
    delta = abs(fmax - fmin)
    accuracy = (abs(fmax) + abs(fmin)) * tolerance
    return delta < (accuracy + 1e-6)


_POINT_NAMES = ("surface_speed_m_min", "chipload_mm", "woc_mm", "doc_mm")


def _objective(active_variables: list[str], request: RecommendationRequest, fixed_point: dict[str, float]):
    """The simplex's objective: the score of the cut at a vector of the active variables, the rest fixed."""
    fixed = _fixed_values(request)
    base = [fixed_point[name] for name in _POINT_NAMES]
    slots = [_POINT_NAMES.index(name) for name in active_variables]

    def objective(vector: list[float]) -> float:
        values = base.copy()
        for slot, value in zip(slots, vector):
            values[slot] = value
        return _evaluate(request, fixed, values[0], values[1], values[2], values[3], False)[1]

    return objective


def _vector_point(active_variables: list[str], vector: list[float], fixed_point: dict[str, float]) -> dict[str, float]:
    point = dict(fixed_point)
    for index, name in enumerate(active_variables):
        point[name] = vector[index]
    return point


def _range_for_name(constraints: CutConstraints, name: str):
    return getattr(constraints, name)


def _explain_recommendation(request: RecommendationRequest, result: CutResult) -> CutResult:
    """Describe proximity to bounds, without claiming a causal/global optimum."""
    constraints, machine, tool = request.constraints, request.machine, request.tool
    limits = {}

    def add(name, value, lower, upper, unit, source):
        fixed = lower is not None and lower == upper
        scale = upper - lower if lower is not None and not fixed else upper
        tolerance = max(abs(scale) * 0.02, 1e-12)
        limits[name] = dict(
            value=value, lower=lower, upper=upper, unit=unit, source=source,
            fixed=fixed,
            near_lower_bound=(not fixed and lower is not None and abs(value - lower) <= tolerance),
            near_upper_bound=(not fixed and abs(upper - value) <= tolerance),
        )

    for name, unit in (("doc_mm", "mm"), ("woc_mm", "mm"),
                       ("surface_speed_m_min", "m/min"), ("chipload_mm", "mm")):
        bounds = getattr(constraints, name)
        add(name, getattr(result, name), bounds.minimum, bounds.maximum, unit, "request")
    add("rpm", result.rpm, machine.min_rpm, machine.max_rpm, "rpm", "machine")
    add("feed", result.feed_mm_min, None, machine.max_feed_mm_min, "mm/min", "machine")
    add("power", result.power_kw, None, machine.spindle_power_kw * machine.power_scale, "kW", "machine")
    add("torque", result.torque_nm, None, result.available_torque_nm, "N m", "machine_at_recommended_rpm")
    max_deflection = _deflection_limit(constraints, tool)
    if max_deflection is not None:
        add("deflection", result.deflection_mm, None, max_deflection, "mm",
            "request" if constraints.max_deflection_mm is not None else "tool")
    stress_limit = _stress_limit(request, tool)
    if stress_limit is not None and result.feed_diagnostics.feed_per_tooth_mm is not None:
        add("bending_stress", result.bending_stress_mpa, None, stress_limit, "MPa",
            "request" if constraints.max_bending_stress_mpa is not None else "tool_material")
    add("doc_vs_stickout", result.doc_mm, None, tool.stickout_mm, "mm", "tool")
    if tool.flute_length_mm is not None:
        add("doc_vs_flute_length", result.doc_mm, None, tool.flute_length_mm, "mm", "tool")
    add("woc_vs_tool", result.woc_mm, None, tool.diameter_mm, "mm", "tool")
    if constraints.max_cutting_force_n is not None:
        add("cutting_force", result.cutting_force_n, None, constraints.max_cutting_force_n, "N", "request")
    return replace(result, workholding_diagnostics=dict(mode="normal", applied=False), recommendation_diagnostics=dict(
        objective="maximize_mrr", search_method=("fixed_evaluation" if not _active_variables(constraints)
                                                 else "boundary_seeded_multistart_simplex"),
        global_optimality_proven=False, bound_proximity_fraction=0.02,
        optimized_variables=_active_variables(constraints),
        fixed_variables=[name for name in _fixed_point(constraints) if name not in _active_variables(constraints)],
        limits=limits,
        scope="steady_cut_only",
        phase_feed_basis={
            "cutting": "steady_cut_model",
            "plunge": ("drill_feed_per_revolution" if result.feed_diagnostics.feed_per_tooth_mm is None
                       else "strategy_scaled_heuristic"),
            "ramp": "not_modeled",
            "lead_in_out": "not_modeled",
        },
    ))


WORKHOLDING_FORCE_FRACTIONS = {"gentle": 0.60, "very_gentle": 0.35}


def _recommend_workholding(request: RecommendationRequest) -> CutResult:
    if request.tool.family not in {"flat_endmill", "single_flute_endmill", "bullnose_endmill", "face_mill"} or request.tool.ballnose:
        raise NoValidCutError("workholding presets support constant-diameter modeled milling only; use normal for drilling, ballnose or other geometry")
    normal_request = replace(request, workholding_mode="normal")
    baseline = recommend_cut(normal_request)
    fraction = WORKHOLDING_FORCE_FRACTIONS[request.workholding_mode]
    force_cap = baseline.cutting_force_n * fraction
    if request.constraints.max_cutting_force_n is not None:
        force_cap = min(force_cap, request.constraints.max_cutting_force_n)
    original_deflection = _deflection_limit(request.constraints, request.tool)
    # Without a deflection limit (roughing built without one), force is the budget.
    deflection_cap = None if original_deflection is None else min(original_deflection, baseline.deflection_mm * fraction)
    gentle_request = replace(
        normal_request,
        machine=replace(request.machine, max_rpm=min(request.machine.max_rpm, baseline.rpm),
                        max_feed_mm_min=min(request.machine.max_feed_mm_min, baseline.feed_mm_min)),
        constraints=replace(request.constraints, max_cutting_force_n=force_cap,
                            max_deflection_mm=deflection_cap),
    )
    try:
        selected = recommend_cut(gentle_request)
    except NoValidCutError as exc:
        raise NoValidCutError(
            f"{request.workholding_mode} workholding: no cut found within the reduced load budget; "
            "allow a smaller DOC/WOC or use normal; chipload and cutting-speed floors were preserved",
            exc.best_attempt,
        ) from exc
    return replace(selected, workholding_diagnostics=dict(
        mode=request.workholding_mode, applied=True, force_budget_fraction=fraction,
        max_cutting_force_n=force_cap, max_deflection_mm=deflection_cap,
        max_rpm=gentle_request.machine.max_rpm, max_feed_mm_min=gentle_request.machine.max_feed_mm_min,
        baseline=dict(cutting_force_n=baseline.cutting_force_n, deflection_mm=baseline.deflection_mm,
                      mrr_cm3_min=baseline.mrr_cm3_min, rpm=baseline.rpm, feed_mm_min=baseline.feed_mm_min,
                      doc_mm=baseline.doc_mm, woc_mm=baseline.woc_mm),
        force_ratio=selected.cutting_force_n / baseline.cutting_force_n,
        deflection_ratio=selected.deflection_mm / baseline.deflection_mm,
        mrr_ratio=selected.mrr_cm3_min / baseline.mrr_cm3_min,
        scope="steady_milling_only", workholding_capacity_verified=False,
    ))
