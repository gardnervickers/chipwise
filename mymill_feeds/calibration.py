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

from dataclasses import dataclass

from .models import MachineProfile, MaterialProfile, ToolProfile
from .native_backend import native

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
    ratio: float


@dataclass(frozen=True)
class PowerCalibration:
    material: str
    readings: tuple[PowerReading, ...]
    energy_factor: float
    # Fitted from the readings when their chips span enough, else None.
    measured_exponent: float | None
    profile_exponent: float
    efficiency: float
    tool_wear_factor: float
    min_chip_mm: float
    reference_chip_mm: float
    wide_spread: bool


@dataclass(frozen=True)
class DeflectionCalibration:
    force_n: tuple[float, ...]
    tip_mm: tuple[float, ...]
    model_tool_mm_per_n: float
    measured_tip_mm_per_n: float
    holder_compliance_um_per_n: float
    nut_mm_per_n: float | None
    tool_ratio: float | None
    check_tool: bool


@native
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
    ...


@native
def calibrate_deflection(
    tool: ToolProfile,
    readings: list[tuple[float, float, float | None]],
    *,
    load_from_tip_mm: float = 0.0,
) -> DeflectionCalibration:
    """Holder compliance from (force N, tip mm, nut mm or None) readings."""
    ...


def power_report(result: PowerCalibration, *, machine_file: str) -> str:
    lines = [f"Cutting energy in {result.material} (assuming {result.efficiency:.0%} of the extra power reaches the cut):",
             "  feed mm/min   mean chip mm   MRR cm3/min   measured N/mm2   model N/mm2   ratio"]
    for r in result.readings:
        lines.append(f"  {r.feed_mm_min:11.0f}   {r.chip_mm:12.4f}   {r.mrr_cm3_min:11.3f}   "
                     f"{r.measured_energy_n_mm2:14.0f}   {r.model_energy_n_mm2:11.0f}   {r.ratio:5.2f}")
    lines.append(f"The model's energy is before its {result.tool_wear_factor:g}x allowance for tool wear, "
                 "which still applies on top of the factor.")
    if result.measured_exponent is not None:
        lines.append(f"Fitted chip-thickness exponent {result.measured_exponent:.2f} "
                     f"(profile {result.profile_exponent:.2f}), from the cuts with mean chips of "
                     f"{result.min_chip_mm:g} mm or more, treating chips above "
                     f"{result.reference_chip_mm:g} mm as the reference thickness.")
    if result.wide_spread:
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
        if result.check_tool:
            lines.append("That is more than 25% off: check the stickout, shank diameter and tool material before "
                         "trusting the compliance; the tool's modulus may need its own value.")
    if result.measured_tip_mm_per_n < result.model_tool_mm_per_n:
        lines.append("The tip moved less than the tool alone should bend; check where the force and indicator sit "
                     "and the stickout. Compliance is written as 0.")
    lines += ["", f"Write this into {machine_file}:",
              f"holder_compliance_um_per_n: {result.holder_compliance_um_per_n:.3f}"]
    return "\n".join(lines)
