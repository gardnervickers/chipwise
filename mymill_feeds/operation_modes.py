"""Typed Python interface to the Rust feeds calculator."""
from __future__ import annotations

from dataclasses import asdict, dataclass
from .native_backend import native


def supported_modes(operation: str, cutter_family: str) -> tuple[str, ...]:
    return tuple(operation_mode_capabilities(operation, cutter_family)["supported_modes"])


@native
def operation_mode_capabilities(operation: str, cutter_family: str) -> dict:
    ...


@dataclass(frozen=True)
class OperationModeResolution:
    requested: str
    profile: str
    supported_modes: tuple[str, ...]
    radial_chip_thinning: bool | None
    radial_policy: str
    scope: str = "steady_cut_only"
    objective: str = "maximize_mrr"
    engagement_basis: str = "declared_operation_bounds_not_measured_stock"
    finish_quality_validated: bool = False
    transient_engagement_validated: bool = False

    def as_dict(self) -> dict:
        return asdict(self)


@native
def resolve_operation_mode(
    operation: str,
    cutter_family: str,
    default_profile: str,
    *,
    calculation_mode: str = "default",
    radial_chip_thinning: bool | None = None,
) -> OperationModeResolution:
    ...
