from __future__ import annotations

from dataclasses import asdict, dataclass, field
from typing import Any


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


@dataclass(frozen=True)
class StrategyProfile:
    name: str
    adaptive: bool = False
    surface_speed_scale: float = 1.0
    chipload_scale: float = 1.0
    plunge_rate_scale: float = 1.0
    description: str = ""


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

    def as_dict(self) -> dict[str, Any]:
        return asdict(self)
