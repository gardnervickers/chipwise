"""Typed Python interface to the Rust feeds calculator."""
from __future__ import annotations

from dataclasses import asdict, dataclass, field

from .models import MachineProfile, MaterialProfile, Range, StrategyProfile, ToolProfile
from .native_backend import native


DEEP_HOLE_REFERENCE = "https://images.toolsid.com/unibit/items/pdf/reference-guide.pdf"


@dataclass(frozen=True)
class DeepHoleDerating:
    depth_to_diameter: float
    surface_speed_scale: float
    feed_scale: float
    beyond_table: bool
    reference_url: str = DEEP_HOLE_REFERENCE

    def as_dict(self) -> dict:
        return asdict(self)


@native
def deep_hole_derating(depth_mm: float, diameter_mm: float) -> DeepHoleDerating:
    ...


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


@native
def pilot_plan(machine: MachineProfile, *, diameter_mm: float, torque_nm: float, rpm: float,
               pilot_diameter_mm: float | None = None, max_drills: int = 4) -> PilotPlan | None:
    ...


@dataclass(frozen=True)
class TappingResult:
    rpm: float
    power_kw: float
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


@native
def tapping_alternative(machine: MachineProfile, tap: TappingResult) -> tuple[str, float, float] | None:
    ...


@native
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
    ...


REAMING_RULE = ("Reaming speed 1/2-2/3 of drilling speed and feed 2-3x drilling feed per revolution "
                "(common machining rule of thumb).")


@native
def reaming_ranges(drill_speed: Range, drill_feed_per_rev: Range) -> tuple[Range, Range]:
    ...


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


@native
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
    ...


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
    cutting_force_n: float
    torque_nm: float
    valid: bool
    violations: dict[str, float]
    warnings: list[str]
    constraint_utilization: dict[str, float] = field(default_factory=dict)
    peak_cutting_force_n: float = 0.0

    def as_dict(self) -> dict:
        return asdict(self)


@native
def circular_engagement_deg(*, cut_radius_mm: float, wall_radius_mm: float, cutter_diameter_mm: float,
                            internal: bool) -> float:
    ...


@native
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
    ...
