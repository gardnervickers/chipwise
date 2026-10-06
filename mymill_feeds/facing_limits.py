"""Resolve explicit indexable-cutter limits without inferring insert capability."""
from __future__ import annotations

import math
from dataclasses import asdict, dataclass
from collections.abc import Mapping

from .models import Range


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


def _number(value: object, name: str, *, positive: bool = True) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise ValueError(f"{name} must be a finite number" + (" greater than zero" if positive else ""))
    try:
        result = float(value)
    except (ValueError, OverflowError) as exc:
        raise ValueError(f"{name} must be a finite number") from exc
    if not math.isfinite(result) or (positive and result <= 0):
        raise ValueError(f"{name} must be a finite number" + (" greater than zero" if positive else ""))
    return result


def resolve_facing_limits(
    facing_limits: Mapping,
    *,
    aggressiveness: float,
    requested_max_doc_mm: float,
) -> FacingLimitResolution:
    """Validate declared limits and narrow the upper chipload bound only.

    The caller must establish cutter/insert/material applicability and dispatch
    only for indexable face mills. Provenance is a declaration, not independent
    manufacturer verification. Missing data never inherits current operation
    feed or derives axial capability from flute length/cutter diameter.

    Pass returned chipload_mm explicitly to calculate(...) to avoid any further
    strategy scaling. Existing CutConstraints enforce this floor; power-limited
    cuts may reduce DOC/WOC or fail rather than relax it. The returned DOC ceiling
    is not a command to cut at that depth and does not select a DOC lower bound.
    """
    if not isinstance(facing_limits, Mapping):
        raise ValueError("Needs facing limits: supply chipload bounds, maximum axial DOC and provenance")
    chip = facing_limits.get("chipload_mm")
    if not isinstance(chip, Mapping):
        raise ValueError("Needs facing limits: chipload_mm requires minimum and maximum")
    low = _number(chip.get("minimum"), "facing_limits.chipload_mm.minimum")
    high = _number(chip.get("maximum"), "facing_limits.chipload_mm.maximum")
    if high < low:
        raise ValueError("facing_limits.chipload_mm.maximum must be at least minimum")
    depth = _number(facing_limits.get("max_axial_doc_mm"), "facing_limits.max_axial_doc_mm")
    requested = _number(requested_max_doc_mm, "requested_max_doc_mm")
    level = _number(aggressiveness, "aggressiveness", positive=False)
    if not 0 <= level <= 100:
        raise ValueError("aggressiveness must be between 0 and 100")
    source = facing_limits.get("source")
    if not isinstance(source, str) or not source.strip():
        raise ValueError("Needs facing limits: source must describe the applicable cutting data")
    basis = facing_limits.get("basis")
    if basis not in ("manufacturer", "user_assumption"):
        raise ValueError("facing_limits.basis must be manufacturer or user_assumption")
    effective_high = min(high, max(low, low + (high - low) * (level / 100)))
    return FacingLimitResolution(
        chipload_mm=Range(low, effective_high), max_doc_mm=min(requested, depth),
        original_chipload_mm=Range(low, high), max_axial_doc_mm=depth,
        requested_max_doc_mm=requested, source=source.strip(), basis=basis,
        aggressiveness=level,
    )
