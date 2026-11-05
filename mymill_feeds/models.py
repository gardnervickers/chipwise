from __future__ import annotations

import math
from dataclasses import asdict, dataclass, field
from typing import Any

# Roughing (the "report" deflection policy) holds tool deflection to this
# multiple of the tool's max_deflection_mm unless the strategy sets its own
# deflection_scale, and warns above ROUGHING_DEFLECTION_WARNING_SCALE times it.
ROUGHING_DEFLECTION_SCALE = 4.0
ROUGHING_DEFLECTION_WARNING_SCALE = 2.0


@dataclass(frozen=True)
class Range:
    minimum: float
    maximum: float

    def __post_init__(self) -> None:
        if self.minimum > self.maximum:
            raise ValueError(f"invalid range: {self.minimum} > {self.maximum}")

    @classmethod
    def fixed(cls, value: float) -> "Range":
        return cls(value, value)

    @property
    def span(self) -> float:
        return self.maximum - self.minimum

    @property
    def midpoint(self) -> float:
        return (self.minimum + self.maximum) / 2.0

    @property
    def is_fixed(self) -> bool:
        return self.span <= 1e-12

    def contains(self, value: float) -> bool:
        return self.minimum <= value <= self.maximum


@dataclass(frozen=True)
class SpindleRange:
    """One belt/gear range. Power defaults to the machine's spindle power."""
    name: str
    min_rpm: float
    max_rpm: float
    peak_torque_rpm: float
    spindle_power_kw: float | None = None


@dataclass(frozen=True)
class MachineProfile:
    name: str
    min_rpm: float
    max_rpm: float
    peak_torque_rpm: float
    max_feed_mm_min: float
    spindle_power_kw: float
    description: str = ""
    power_scale: float = 1.0
    torque_scale: float = 1.0
    surface_speed_scale: float = 1.0
    chipload_scale: float = 1.0
    # Optional spindle thrust limit for drilling (bearing/quill rating), in N.
    max_thrust_n: float | None = None
    # Optional belt/gear ranges. When present, torque at an RPM comes from the
    # best range covering it; min_rpm/max_rpm must span the ranges.
    speed_ranges: tuple[SpindleRange, ...] = ()
    # Optional axis acceleration, used to report the smallest arc radius at
    # which the programmed feed can actually be held.
    max_accel_mm_s2: float | None = None
    # Measured on this machine with chipwise calibrate-power and
    # calibrate-deflection. energy_factors multiply a material's modeled
    # cutting energy, as (material profile, factor) pairs; materials without
    # one use 1. holder_compliance_um_per_n is the holder and spindle's give at
    # the tool, added to the tool's own bending, which the model otherwise
    # treats as clamped rigidly.
    energy_factors: tuple[tuple[str, float], ...] = ()
    holder_compliance_um_per_n: float = 0.0

    def energy_factor(self, material: str) -> float:
        return dict(self.energy_factors).get(material, 1.0)


@dataclass(frozen=True)
class ToolMaterialOverride:
    surface_speed_m_min: Range | None = None
    chipload_mm: Range | None = None


@dataclass(frozen=True)
class ToolMaterialAdjustment:
    surface_speed_scale: float = 1.0
    chipload_scale: float = 1.0


@dataclass(frozen=True)
class ToolFamilyProfile:
    name: str
    geometry: str = "flat"
    ballnose: bool = False
    description: str = ""
    material_adjustments: dict[str, ToolMaterialAdjustment] = field(default_factory=dict)


@dataclass(frozen=True)
class GeometrySource:
    source: str
    basis: str  # explicit, profile, legacy_proxy, estimated, or default
    unit: str


@dataclass(frozen=True)
class ToolProfile:
    name: str
    tool_material: str
    diameter_mm: float
    flutes: int
    stickout_mm: float
    flute_length_mm: float | None = None
    helix_angle_deg: float = 30.0
    modulus_gpa: float | None = None
    ballnose: bool = False
    max_deflection_mm: float = 0.0254
    description: str = ""
    tool_id: str | None = None
    tool_number: int | None = None
    family: str = "flat_endmill"
    status: str = "draft"
    manufacturer: str = ""
    product_name: str = ""
    product_url: str = ""
    coating: str = ""
    source_label: str = ""
    notes: str = ""
    tags: tuple[str, ...] = ()
    material_adjustments: dict[str, ToolMaterialAdjustment] = field(default_factory=dict)
    material_overrides: dict[str, ToolMaterialOverride] = field(default_factory=dict)
    corner_radius_mm: float | None = None
    tip_diameter_mm: float | None = None
    included_angle_deg: float | None = None
    geometry_sources: dict[str, GeometrySource] = field(default_factory=dict)
    # Shank (Fusion SFDM) and shoulder length (cutting diameter extends this far
    # from the tip before the shank begins). Used for stepped-stiffness deflection.
    shank_diameter_mm: float | None = None
    shoulder_length_mm: float | None = None

    def __post_init__(self) -> None:
        for name in ("corner_radius_mm", "tip_diameter_mm", "included_angle_deg",
                     "shank_diameter_mm", "shoulder_length_mm"):
            value = getattr(self, name)
            if value is None:
                continue
            if isinstance(value, bool) or not math.isfinite(value) or value < 0:
                raise ValueError(f"{name} must be finite and nonnegative")
        if self.corner_radius_mm is not None and self.corner_radius_mm > self.diameter_mm / 2:
            raise ValueError("corner radius exceeds cutter radius")
        if self.tip_diameter_mm is not None and self.tip_diameter_mm > self.diameter_mm:
            raise ValueError("tip diameter exceeds cutter diameter")
        if self.included_angle_deg is not None and not 0 < self.included_angle_deg < 180:
            raise ValueError("included angle must be between 0 and 180 degrees")



@dataclass(frozen=True)
class ToolingRecommendation:
    surface_speed_m_min: Range
    chipload_ratio: Range


@dataclass(frozen=True)
class MaterialProfile:
    name: str
    unit_power_kw_per_cm3_min: float
    tooling: dict[str, ToolingRecommendation]
    description: str = ""
    # Kienzle exponent mc: specific cutting energy scales with (h_ref / h_mean)^mc.
    # unit_power_kw_per_cm3_min is treated as the value at REFERENCE_CHIP_THICKNESS_MM.
    chip_thickness_exponent: float = 0.25


@dataclass(frozen=True)
class StrategyProfile:
    name: str
    adaptive: bool = False
    surface_speed_scale: float = 1.0
    chipload_scale: float = 1.0
    plunge_rate_scale: float = 1.0
    description: str = ""
    # Multiplier on the tool's max_deflection_mm. Roughing tolerates more
    # deflection than finishing; an explicit request limit is never scaled.
    # None infers ROUGHING_DEFLECTION_SCALE under the "report" policy and 1
    # under "limit".
    deflection_scale: float | None = None
    # "limit" or "report"; None infers "limit" for finishing strategies and
    # "report" otherwise, so external profiles without the field behave sensibly.
    deflection_policy: str | None = None
    # Whether the feed is raised for radial chip thinning below half-diameter
    # engagement. None infers it: on for adaptive and finishing strategies,
    # whose light radial cuts thin the chip, off otherwise. A caller's
    # explicit choice always wins.
    radial_chip_thinning: bool | None = None

    @property
    def resolved_deflection_policy(self) -> str:
        if self.deflection_policy is not None:
            return self.deflection_policy
        return "limit" if "finishing" in self.name else "report"

    @property
    def resolved_deflection_scale(self) -> float:
        if self.deflection_scale is not None:
            return self.deflection_scale
        return ROUGHING_DEFLECTION_SCALE if self.resolved_deflection_policy == "report" else 1.0

    @property
    def resolved_radial_chip_thinning(self) -> bool:
        if self.radial_chip_thinning is not None:
            return self.radial_chip_thinning
        return self.adaptive or "finishing" in self.name


@dataclass(frozen=True)
class CutConstraints:
    doc_mm: Range
    woc_mm: Range
    surface_speed_m_min: Range
    chipload_mm: Range
    adaptive: bool = False
    plunge_rate_scale: float = 1.0
    max_deflection_mm: float | None = None
    # None preserves legacy strategy behavior. False lets CAM own radial correction.
    radial_chip_thinning: bool | None = None
    max_cutting_force_n: float | None = None
    # Optional limit on theoretical cusp height (feed marks, and ball/corner
    # stepover scallops), for finishing.
    max_cusp_height_mm: float | None = None
    # Optional Taylor tool-life floor relative to running at the minimum of
    # the surface-speed range: 0.5 accepts at most halving tool life.
    min_relative_tool_life: float | None = None
    # "limit": max_deflection_mm, or the tool's own limit, is a hard
    # constraint (finishing, wall accuracy).
    # "report": tool breakage (bending stress) is the hard limit (roughing),
    # and deflection is held only to an explicit max_deflection_mm, which
    # calculate() sets to the tool's limit times the strategy's
    # deflection_scale.
    deflection_policy: str = "limit"
    # Allowable bending stress at the tool's weakest section; None uses the
    # tool-material default when the policy is "report".
    max_bending_stress_mpa: float | None = None
    # A twist drill opening a hole of this diameter cuts only the ring outside
    # it, so at the same feed per revolution it needs less torque and thrust.
    pilot_diameter_mm: float | None = None


@dataclass(frozen=True)
class RecommendationRequest:
    machine: MachineProfile
    tool: ToolProfile
    material: MaterialProfile
    constraints: CutConstraints
    strategy: StrategyProfile | None = None
    restarts: int = 48
    initialization_tries: int = 64
    seed: int = 0
    workholding_mode: str = "normal"


@dataclass(frozen=True)
class ToolTableEntry:
    tool_number: int
    pocket: int | None
    diameter_mm: float | None
    z_offset_mm: float | None
    label: str

    def as_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class ToolCatalogEntry:
    tool_id: str
    tool_number: int | None
    diameter_mm: float | None
    label: str
    has_metadata: bool
    missing_fields: tuple[str, ...] = ()
    tool: ToolProfile | None = None

    def as_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class FeedDiagnostics:
    """Programmed advance and applied multipliers, separate from input chipload."""

    feed_per_revolution_mm: float
    feed_per_tooth_mm: float | None
    radial_chip_thinning_enabled: bool
    radial_feed_multiplier: float
    axial_feed_multiplier: float
    # Actual maximum and mean undeformed chip thickness after any thinning.
    max_chip_thickness_mm: float | None = None
    mean_chip_thickness_mm: float | None = None


@dataclass(frozen=True)
class CutResult:
    rpm: float
    feed_mm_min: float
    plunge_mm_min: float
    doc_mm: float
    woc_mm: float
    surface_speed_m_min: float
    chipload_mm: float
    adjusted_chipload_mm: float
    mrr_cm3_min: float
    power_kw: float
    torque_nm: float
    available_torque_nm: float
    cutting_force_n: float
    deflection_mm: float
    effective_diameter_mm: float
    tool_engagement_angle_deg: float
    axial_chip_thinning_factor: float
    radial_chip_thinning_factor: float
    feed_correction_factor: float
    valid: bool
    violations: dict[str, float] = field(default_factory=dict)
    constraint_utilization: dict[str, float] = field(default_factory=dict)
    limiting_constraints: list[str] = field(default_factory=list)
    score: float = 0.0
    feed_diagnostics: FeedDiagnostics | None = None
    # cutting_force_n is the rotation-averaged tangential force (from power).
    # peak_cutting_force_n is the peak resultant (tangential + radial) used for deflection.
    peak_cutting_force_n: float = 0.0
    bending_stress_mpa: float = 0.0
    specific_cutting_energy_kw_per_cm3_min: float = 0.0
    thrust_force_n: float | None = None
    warnings: list[str] = field(default_factory=list)
    spindle_range: str | None = None
    surface_diagnostics: dict[str, Any] | None = None
    recommendation_diagnostics: dict[str, Any] | None = None
    workholding_diagnostics: dict[str, Any] | None = None

    def as_dict(self) -> dict[str, Any]:
        return asdict(self)
