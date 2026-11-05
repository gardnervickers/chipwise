"""Turn measurements at the mill into the machine's calibration factors.

Power: straight cuts with a known end mill, spindle power read at idle and
while cutting at the same RPM. The extra power, times the share that reaches
the cut, is compared with the model's cutting power for the same chip, before
the model's allowance for tool wear, so the factor corrects the material's
cutting energy and the wear allowance still applies on top. Several cuts with
chips from about 0.03 to 0.1 mm also show whether the chip-thickness exponent
fits.

Deflection: a known side force near the tip and a dial indicator reading
there. What the tool's own bending does not explain is the holder and
spindle's give, written as a compliance in micrometres per newton.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, replace

from .engine import (
    MIN_KIENZLE_CHIP_THICKNESS_MM, TOOL_WEAR_POWER_FACTOR, _normalized_tool, _tip_deflection_mm, evaluate_cut,
)
from .models import CutConstraints, MachineProfile, MaterialProfile, Range, RecommendationRequest, ToolProfile

# Share of the extra electrical power, at the drive's supply, that reaches the
# cut; the rest is motor and drive loss, which grows with load.
DEFAULT_DRIVE_EFFICIENCY = 0.8


@dataclass(frozen=True)
class PowerReading:
    feed_mm_min: float
    cutting_w: float
    chip_mm: float
    mrr_cm3_min: float
    measured_kw: float
    model_kw: float
    measured_energy_n_mm2: float
    model_energy_n_mm2: float

    @property
    def ratio(self) -> float:
        return self.measured_kw / self.model_kw


@dataclass(frozen=True)
class PowerCalibration:
    material: str
    readings: tuple[PowerReading, ...]
    energy_factor: float
    # Fitted from the readings when their chips span enough, else None.
    measured_exponent: float | None
    profile_exponent: float
    efficiency: float


@dataclass(frozen=True)
class DeflectionCalibration:
    force_n: tuple[float, ...]
    tip_mm: tuple[float, ...]
    model_tool_mm_per_n: float
    measured_tip_mm_per_n: float
    holder_compliance_um_per_n: float
    # From collet-nut readings, when given.
    nut_mm_per_n: float | None = None

    @property
    def tool_ratio(self) -> float | None:
        """Measured bending of the tool itself (tip net of nut) over the model's."""
        if self.nut_mm_per_n is None:
            return None
        return (self.measured_tip_mm_per_n - self.nut_mm_per_n) / self.model_tool_mm_per_n


def calibrate_power(
    machine: MachineProfile,
    material: MaterialProfile,
    tool: ToolProfile,
    *,
    rpm: float,
    doc_mm: float,
    woc_mm: float,
    idle_w: float,
    cuts: list[tuple[float, float]],
    efficiency: float = DEFAULT_DRIVE_EFFICIENCY,
) -> PowerCalibration:
    """Energy factor from (feed mm/min, cutting W) readings at one RPM, stepdown and WOC."""
    for value, label in ((rpm, "RPM"), (doc_mm, "Stepdown"), (woc_mm, "WOC"), (efficiency, "Efficiency")):
        if not math.isfinite(value) or value <= 0:
            raise ValueError(f"{label} must be positive")
    if efficiency > 1:
        raise ValueError("Efficiency is the share of the extra power that reaches the cut, at most 1")
    if woc_mm > tool.diameter_mm:
        raise ValueError("WOC cannot exceed the cutter diameter")
    if not cuts:
        raise ValueError("Give at least one cut as FEED:WATTS")
    # The factor is absolute: compare with the uncalibrated model.
    machine = replace(machine, energy_factors=())
    speed = math.pi * tool.diameter_mm * rpm / 1000.0
    readings = []
    for feed, cutting_w in cuts:
        if not math.isfinite(feed) or feed <= 0:
            raise ValueError("Cut feed must be positive")
        if cutting_w <= idle_w:
            raise ValueError(f"The reading at {feed:g} mm/min ({cutting_w:g} W) is not above idle ({idle_w:g} W)")
        chipload = feed / (rpm * tool.flutes)
        request = RecommendationRequest(
            machine=machine, tool=tool, material=material,
            constraints=CutConstraints(
                doc_mm=Range.fixed(doc_mm), woc_mm=Range.fixed(woc_mm), surface_speed_m_min=Range.fixed(speed),
                chipload_mm=Range.fixed(chipload), radial_chip_thinning=False, deflection_policy="report",
            ),
        )
        cut = evaluate_cut(request, surface_speed_m_min=speed, chipload_mm=chipload, woc_mm=woc_mm, doc_mm=doc_mm)
        if cut.power_kw <= 0 or cut.feed_diagnostics is None:
            raise ValueError(f"The model cannot evaluate the cut at {feed:g} mm/min")
        mrr = feed * doc_mm * woc_mm / 1000.0
        model_kw = cut.power_kw / TOOL_WEAR_POWER_FACTOR
        measured_kw = (cutting_w - idle_w) / 1000.0 * efficiency
        readings.append(PowerReading(
            feed_mm_min=feed, cutting_w=cutting_w, chip_mm=cut.feed_diagnostics.mean_chip_thickness_mm,
            mrr_cm3_min=mrr, measured_kw=measured_kw, model_kw=model_kw,
            measured_energy_n_mm2=measured_kw * 60000.0 / mrr, model_energy_n_mm2=model_kw * 60000.0 / mrr,
        ))
    # Least squares through zero, so the larger, better-resolved cuts count most.
    factor = (sum(r.measured_kw * r.model_kw for r in readings)
              / sum(r.model_kw**2 for r in readings))
    return PowerCalibration(
        material=material.name, readings=tuple(readings), energy_factor=factor,
        measured_exponent=_fitted_exponent(readings), profile_exponent=material.chip_thickness_exponent,
        efficiency=efficiency,
    )


def _fitted_exponent(readings: list[PowerReading]) -> float | None:
    """mc in kc ~ h^-mc from three or more cuts whose chips span at least 1.5x.

    Chips thinner than the Kienzle floor rub as much as they cut, and the model
    does not use the exponent there, so they are left out.
    """
    points = [(math.log(r.chip_mm), math.log(r.measured_energy_n_mm2)) for r in readings
              if r.chip_mm >= MIN_KIENZLE_CHIP_THICKNESS_MM]
    if len(points) < 3 or max(x for x, _ in points) - min(x for x, _ in points) < math.log(1.5):
        return None
    mean_x = sum(x for x, _ in points) / len(points)
    mean_y = sum(y for _, y in points) / len(points)
    slope = (sum((x - mean_x) * (y - mean_y) for x, y in points)
             / sum((x - mean_x) ** 2 for x, _ in points))
    return -slope


def calibrate_deflection(
    tool: ToolProfile,
    readings: list[tuple[float, float, float | None]],
    *,
    load_from_tip_mm: float = 0.0,
) -> DeflectionCalibration:
    """Holder compliance from (force N, tip mm, nut mm or None) readings."""
    if not readings:
        raise ValueError("Give at least one reading as FORCE:TIP[:NUT]")
    forces = [force for force, _tip, _nut in readings]
    tips = [tip for _force, tip, _nut in readings]
    if any(not math.isfinite(f) or f <= 0 for f in forces) or any(not math.isfinite(t) or t <= 0 for t in tips):
        raise ValueError("Forces and tip readings must be positive")
    model = _tip_deflection_mm(_normalized_tool(tool), 1.0, load_from_tip_mm=load_from_tip_mm)
    tip_slope = _slope_through_zero(forces, tips)
    nuts = [(force, nut) for force, _tip, nut in readings if nut is not None]
    nut_slope = _slope_through_zero([f for f, _ in nuts], [n for _, n in nuts]) if nuts else None
    return DeflectionCalibration(
        force_n=tuple(forces), tip_mm=tuple(tips), model_tool_mm_per_n=model, measured_tip_mm_per_n=tip_slope,
        holder_compliance_um_per_n=max(0.0, tip_slope - model) * 1000.0, nut_mm_per_n=nut_slope,
    )


def _slope_through_zero(xs: list[float], ys: list[float]) -> float:
    return sum(x * y for x, y in zip(xs, ys)) / sum(x * x for x in xs)


def power_report(result: PowerCalibration, *, machine_file: str) -> str:
    lines = [f"Cutting energy in {result.material} (assuming {result.efficiency:.0%} of the extra power reaches the cut):",
             "  feed mm/min   mean chip mm   MRR cm3/min   measured N/mm2   model N/mm2   ratio"]
    for r in result.readings:
        lines.append(f"  {r.feed_mm_min:11.0f}   {r.chip_mm:12.4f}   {r.mrr_cm3_min:11.3f}   "
                     f"{r.measured_energy_n_mm2:14.0f}   {r.model_energy_n_mm2:11.0f}   {r.ratio:5.2f}")
    lines.append(f"The model's energy is before its {TOOL_WEAR_POWER_FACTOR:g}x allowance for tool wear, "
                 "which still applies on top of the factor.")
    if result.measured_exponent is not None:
        lines.append(f"Fitted chip-thickness exponent {result.measured_exponent:.2f} "
                     f"(profile {result.profile_exponent:.2f}), from the cuts with mean chips of "
                     f"{MIN_KIENZLE_CHIP_THICKNESS_MM:g} mm or more.")
    ratios = [r.ratio for r in result.readings]
    if len(ratios) > 1 and max(ratios) / min(ratios) > 1.3:
        lines.append("The ratios spread by more than 30%; repeat the outliers before trusting the factor.")
    lines += ["", f"Write this into {machine_file}:", "energy_factors:",
              f"  {result.material}: {result.energy_factor:.3f}"]
    return "\n".join(lines)


def deflection_report(result: DeflectionCalibration, *, machine_file: str) -> str:
    um = 1000.0
    lines = [
        f"Tip deflection: measured {result.measured_tip_mm_per_n * um:.3f} um/N, the tool's own bending in the model "
        f"{result.model_tool_mm_per_n * um:.3f} um/N.",
    ]
    if result.nut_mm_per_n is not None:
        lines.append(f"At the collet nut: {result.nut_mm_per_n * um:.3f} um/N; the tool itself bends "
                     f"{result.tool_ratio:.2f}x the model.")
        if abs(result.tool_ratio - 1.0) > 0.25:
            lines.append("That is more than 25% off: check the stickout, shank diameter and tool material before "
                         "trusting the compliance; the tool's modulus may need its own value.")
    if result.measured_tip_mm_per_n < result.model_tool_mm_per_n:
        lines.append("The tip moved less than the tool alone should bend; check where the force and indicator sit "
                     "and the stickout. Compliance is written as 0.")
    lines += ["", f"Write this into {machine_file}:",
              f"holder_compliance_um_per_n: {result.holder_compliance_um_per_n:.3f}"]
    return "\n".join(lines)
