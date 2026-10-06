from __future__ import annotations

import math
import random
from itertools import product
from dataclasses import replace

from .models import CutConstraints, CutResult, FeedDiagnostics, RecommendationRequest, ToolProfile
from .profiles import load_tool_family_profile

TORQUE_CONSTANT = 9549.296585513721
DEFAULT_MODULUS_GPA = {
    "hss": 186.0,
    "carbide": 517.0,
}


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
    tool = _normalized_tool(request.tool)
    machine = request.machine
    constraints = request.constraints
    family = load_tool_family_profile(tool.family)
    drill_like = family.geometry == "drill"

    # Reject malformed angles instead of allowing a nonphysical load estimate
    # to pass the upper-bound power/torque constraints. Zero is a valid helix.
    if not math.isfinite(tool.helix_angle_deg) or not 0.0 <= tool.helix_angle_deg < 90.0:
        return _invalid_result(surface_speed_m_min, chipload_mm, woc_mm, doc_mm, "helix_angle", 1.0)
    unit_power = request.material.unit_power_kw_per_cm3_min
    if not math.isfinite(unit_power) or unit_power <= 0:
        return _invalid_result(surface_speed_m_min, chipload_mm, woc_mm, doc_mm, "unit_power", 1.0)

    error = _input_error(request)
    for name, value in {
        "surface_speed_m_min": surface_speed_m_min, "chipload_mm": chipload_mm,
        "woc_mm": woc_mm, "doc_mm": doc_mm,
    }.items():
        if not math.isfinite(value) or value <= 0:
            error = name
            break
    if error:
        return _invalid_result(surface_speed_m_min, chipload_mm, woc_mm, doc_mm, error, 1.0)

    radius_mm = tool.diameter_mm / 2.0
    if radius_mm <= 0 or surface_speed_m_min <= 0:
        return _invalid_result(surface_speed_m_min, chipload_mm, woc_mm, doc_mm, "geometry", 1.0)

    effective_diameter_mm = (
        tool.diameter_mm
        if (not tool.ballnose or doc_mm >= radius_mm)
        else 2.0 * math.sqrt(max(0.0, (radius_mm**2) - ((radius_mm - doc_mm) ** 2)))
    )
    if effective_diameter_mm <= 0:
        return _invalid_result(surface_speed_m_min, chipload_mm, woc_mm, doc_mm, "effective_diameter", 1.0)

    axial_factor = (
        1.0
        if (not tool.ballnose or doc_mm >= radius_mm)
        else min(1.0, math.sqrt(max(0.0, 1.0 - ((1.0 - (doc_mm / radius_mm)) ** 2))))
    )
    radial_enabled = not drill_like and (
        constraints.adaptive
        if constraints.radial_chip_thinning is None
        else constraints.radial_chip_thinning
    )
    radial_factor = (
        1.0
        if (not radial_enabled or woc_mm >= effective_diameter_mm / 2.0)
        else min(1.0, math.sqrt(max(0.0, 1.0 - ((1.0 - ((2.0 * woc_mm) / effective_diameter_mm)) ** 2))))
    )
    feed_factor = axial_factor * radial_factor
    if feed_factor <= 0:
        return _invalid_result(surface_speed_m_min, chipload_mm, woc_mm, doc_mm, "feed_factor", 1.0)

    tool_engagement_angle = (
        180.0
        if drill_like
        else math.degrees(math.acos(max(-1.0, min(1.0, 1.0 - (min(woc_mm, tool.diameter_mm) / radius_mm)))))
    )
    rpm = (surface_speed_m_min * 1000.0) / (math.pi * effective_diameter_mm)

    adjusted_chipload_mm = chipload_mm / feed_factor
    if drill_like:
        feed_mm_min = adjusted_chipload_mm * rpm
        plunge_mm_min = feed_mm_min * constraints.plunge_rate_scale
        # Axial drilling removes a circular cross section, independent of hole
        # depth. Without point geometry this is a full-engagement load estimate
        # (an upper bound on removal rate during entry and spot drilling).
        mrr_cm3_min = (feed_mm_min * math.pi * radius_mm**2) / 1000.0
    else:
        feed_mm_min = adjusted_chipload_mm * tool.flutes * rpm
        plunge_mm_min = rpm * chipload_mm * constraints.plunge_rate_scale
        mrr_cm3_min = (feed_mm_min * woc_mm * doc_mm) / 1000.0

    helix_adjustment = 1.0 - (0.01 * (tool.helix_angle_deg - 14.0))
    unit_power_kw_per_cm3 = request.material.unit_power_kw_per_cm3_min * helix_adjustment
    power_kw = mrr_cm3_min * unit_power_kw_per_cm3

    torque_nm = (power_kw * TORQUE_CONSTANT) / rpm
    max_torque_nm = (machine.spindle_power_kw * TORQUE_CONSTANT) / machine.peak_torque_rpm
    available_torque_nm = min(1.0, machine.peak_torque_rpm / rpm) * max_torque_nm * machine.torque_scale
    cutting_force_n = (60000.0 * power_kw) / surface_speed_m_min

    if drill_like:
        deflection_mm = 0.0
    else:
        modulus_n_mm2 = tool.modulus_gpa * 1000.0
        second_moment_mm4 = (math.pi * (tool.diameter_mm**4)) / 64.0
        deflection_mm = (cutting_force_n * (tool.stickout_mm**3)) / (3.0 * modulus_n_mm2 * second_moment_mm4)
    effective_power_limit_kw = machine.spindle_power_kw * machine.power_scale

    violations = _collect_violations(
        request=request,
        rpm=rpm,
        feed_mm_min=feed_mm_min,
        power_kw=power_kw,
        effective_power_limit_kw=effective_power_limit_kw,
        torque_nm=torque_nm,
        available_torque_nm=available_torque_nm,
        deflection_mm=deflection_mm,
        surface_speed_m_min=surface_speed_m_min,
        chipload_mm=chipload_mm,
        woc_mm=woc_mm,
        doc_mm=doc_mm,
        tool=tool,
    )
    if constraints.max_cutting_force_n is not None and cutting_force_n > constraints.max_cutting_force_n:
        violations["cutting_force_max"] = (cutting_force_n - constraints.max_cutting_force_n) / constraints.max_cutting_force_n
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
    valid = not violations
    limiting_constraints = [
        name for name, _ratio in sorted(constraint_utilization.items(), key=lambda item: item[1], reverse=True)[:3]
    ]
    score = -mrr_cm3_min if valid else 1.0 + sum(violations.values())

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
        ),
    )


def recommend_cut(request: RecommendationRequest) -> CutResult:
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

    best_result: CutResult | None = None
    best_invalid: CutResult | None = None

    def starts():
        yield from _boundary_starts(request)
        for _ in range(request.restarts):
            yield _sample_valid_start(request, rng)

    for start in starts():
        if start is None:
            continue
        initial = evaluate_cut(request, **start)
        if not initial.valid:
            if best_invalid is None or initial.score < best_invalid.score:
                best_invalid = initial
            continue
        # Keep the feasible seed even if numerical optimization fails to improve it.
        if best_result is None or initial.mrr_cm3_min > best_result.mrr_cm3_min:
            best_result = initial
        vector = [start[name] for name in active_variables]
        best_score = _amoeba(active_variables, vector, request, fixed_point)
        candidate = _vector_to_result(active_variables, vector, request, fixed_point)
        if candidate.valid and (best_result is None or candidate.mrr_cm3_min > best_result.mrr_cm3_min):
            best_result = candidate
        if not candidate.valid and (best_invalid is None or candidate.score < best_invalid.score):
            best_invalid = candidate
        if best_score < 0 and best_result is not None:
            continue

    if best_result is None:
        midpoint = _vector_to_result(
            active_variables,
            [_range_for_name(request.constraints, name).midpoint for name in active_variables],
            request,
            fixed_point,
        )
        if best_invalid is None or midpoint.score < best_invalid.score:
            best_invalid = midpoint
        raise NoValidCutError("no valid cut found for the requested machine/tool/material envelope", best_invalid)

    return _explain_recommendation(request, best_result)


def _input_error(request: RecommendationRequest) -> str | None:
    if request.workholding_mode not in ("normal", "gentle", "very_gentle"):
        return "workholding_mode must be normal, gentle or very_gentle"
    force_limit = request.constraints.max_cutting_force_n
    if force_limit is not None and (isinstance(force_limit, bool) or not math.isfinite(force_limit) or force_limit <= 0):
        return "max_cutting_force_n must be finite and positive"
    if request.constraints.radial_chip_thinning is not None and type(request.constraints.radial_chip_thinning) is not bool:
        return "radial_chip_thinning must be a boolean or None"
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
    for doc, woc, chip in product(sorted(docs), sorted(widths), samples(c.chipload_mm)):
        diameter = tool.diameter_mm
        if tool.ballnose and doc < diameter / 2:
            diameter = 2 * math.sqrt(doc * (diameter - doc))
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


def _normalized_tool(tool: ToolProfile) -> ToolProfile:
    if tool.modulus_gpa is not None:
        return tool
    return replace(tool, modulus_gpa=DEFAULT_MODULUS_GPA[tool.tool_material.lower()])


def _collect_violations(
    *,
    request: RecommendationRequest,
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
    tool: ToolProfile,
) -> dict[str, float]:
    violations: dict[str, float] = {}
    machine = request.machine
    constraints = request.constraints

    _range_violation("surface_speed_m_min", surface_speed_m_min, constraints.surface_speed_m_min, violations)
    _range_violation("chipload_mm", chipload_mm, constraints.chipload_mm, violations)
    _range_violation("doc_mm", doc_mm, constraints.doc_mm, violations)
    _range_violation("woc_mm", woc_mm, constraints.woc_mm, violations)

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

    max_deflection = constraints.max_deflection_mm or tool.max_deflection_mm
    if deflection_mm > max_deflection:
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
    max_deflection = request.constraints.max_deflection_mm or tool.max_deflection_mm

    utilization = {
        "rpm": max(rpm / max(machine.max_rpm, 1.0), machine.min_rpm / max(rpm, 1.0)),
        "feed": feed_mm_min / max(machine.max_feed_mm_min, 1.0),
        "power": power_kw / max(effective_power_limit_kw, 1e-6),
        "torque": torque_nm / max(available_torque_nm, 1e-6),
        "deflection": deflection_mm / max(max_deflection, 1e-6),
    }
    return {name: max(0.0, ratio) for name, ratio in utilization.items()}


def _range_violation(name: str, value: float, value_range, violations: dict[str, float]) -> None:
    if value < value_range.minimum:
        violations[f"{name}_min"] = (value_range.minimum - value) / max(value_range.minimum, 1.0)
    if value > value_range.maximum:
        violations[f"{name}_max"] = (value - value_range.maximum) / max(value_range.maximum, 1.0)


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
    for _ in range(request.initialization_tries):
        point = {
            "surface_speed_m_min": _sample_from_range(request.constraints.surface_speed_m_min, rng),
            "chipload_mm": _sample_from_range(request.constraints.chipload_mm, rng),
            "woc_mm": _sample_from_range(request.constraints.woc_mm, rng),
            "doc_mm": _sample_from_range(request.constraints.doc_mm, rng),
        }
        result = evaluate_cut(request, **point)
        if result.valid:
            return point
    return None


def _sample_from_range(value_range, rng: random.Random) -> float:
    if value_range.is_fixed:
        return value_range.minimum
    return value_range.minimum + (rng.random() * value_range.span)


def _amoeba(active_variables: list[str], point: list[float], request: RecommendationRequest, fixed_point: dict[str, float]) -> float:
    dimension = len(active_variables)
    simplex = _make_simplex(active_variables, point, request)
    fx = [_objective(active_variables, vertex, request, fixed_point) for vertex in simplex]
    count = 100
    extremes = {"hi": 0, "lo": 0, "nhi": 0}
    while count > 0:
        count -= 1
        _simplex_extremes(dimension, fx, extremes)
        midpoint, line = _simplex_bearings(dimension, simplex, extremes["hi"])
        if _check_tolerance(fx[extremes["hi"]], fx[extremes["lo"]], 1e-5):
            break
        _update_simplex(dimension, simplex, fx, extremes["hi"], midpoint, line, -1.0, active_variables, request, fixed_point)
        if fx[extremes["hi"]] < fx[extremes["lo"]]:
            _update_simplex(dimension, simplex, fx, extremes["hi"], midpoint, line, -2.0, active_variables, request, fixed_point)
        elif fx[extremes["hi"]] >= fx[extremes["nhi"]]:
            updated = _update_simplex(
                dimension,
                simplex,
                fx,
                extremes["hi"],
                midpoint,
                line,
                0.5,
                active_variables,
                request,
                fixed_point,
            )
            if updated == 0:
                _contract_simplex(dimension, simplex, fx, extremes["lo"], active_variables, request, fixed_point)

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
    active_variables: list[str],
    request: RecommendationRequest,
    fixed_point: dict[str, float],
) -> int:
    next_point = [midpoint[index] + (scale * line[index]) for index in range(dimension)]
    new_fx = _objective(active_variables, next_point, request, fixed_point)
    if new_fx < fx[idx]:
        simplex[idx] = next_point
        fx[idx] = new_fx
        return 1
    return 0


def _contract_simplex(
    dimension: int,
    simplex: list[list[float]],
    fx: list[float],
    lo: int,
    active_variables: list[str],
    request: RecommendationRequest,
    fixed_point: dict[str, float],
) -> None:
    for row_index in range(dimension + 1):
        if row_index == lo:
            continue
        simplex[row_index] = [
            (simplex[lo][col_index] + simplex[row_index][col_index]) / 2.0 for col_index in range(dimension)
        ]
        fx[row_index] = _objective(active_variables, simplex[row_index], request, fixed_point)


def _check_tolerance(fmax: float, fmin: float, tolerance: float) -> bool:
    delta = abs(fmax - fmin)
    accuracy = (abs(fmax) + abs(fmin)) * tolerance
    return delta < (accuracy + 1e-6)


def _objective(active_variables: list[str], vector: list[float], request: RecommendationRequest, fixed_point: dict[str, float]) -> float:
    result = _vector_to_result(active_variables, vector, request, fixed_point)
    return result.score


def _vector_to_result(
    active_variables: list[str],
    vector: list[float],
    request: RecommendationRequest,
    fixed_point: dict[str, float],
) -> CutResult:
    point = dict(fixed_point)
    for index, name in enumerate(active_variables):
        point[name] = vector[index]
    return evaluate_cut(request, **point)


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
    add("deflection", result.deflection_mm, None,
        constraints.max_deflection_mm or tool.max_deflection_mm, "mm",
        "request" if constraints.max_deflection_mm is not None else "tool")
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
    original_deflection = request.constraints.max_deflection_mm or request.tool.max_deflection_mm
    deflection_cap = min(original_deflection, baseline.deflection_mm * fraction)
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
