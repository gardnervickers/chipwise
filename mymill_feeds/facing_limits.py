"""Typed Python interface to the Rust feeds calculator."""
from __future__ import annotations

from dataclasses import asdict, dataclass
from collections.abc import Mapping

from .models import Range
from .native_backend import native


@dataclass(frozen=True)
class FacingLimitResolution:
    chipload_mm: Range
    max_doc_mm: float
    original_chipload_mm: Range
    max_axial_doc_mm: float
    requested_max_doc_mm: float
    source: str
    basis: str
    aggressiveness: float
    insert_load_validated: bool = False

    def as_dict(self) -> dict:
        return asdict(self)


@native
def resolve_facing_limits(
    facing_limits: Mapping,
    *,
    aggressiveness: float,
    requested_max_doc_mm: float,
) -> FacingLimitResolution:
    ...
