"""Bound adaptive radial search without confusing nominal and peak engagement.

This module chooses a search envelope and a native radial-control plan. It does
not solve a cut, verify a toolpath's engagement, or relax axial/user limits.
"""
from __future__ import annotations

import math
from dataclasses import dataclass

from .models import Range


def _positive(value: object, label: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise ValueError(f"{label} must be finite and positive")
    try:
        number = float(value)
    except (ValueError, OverflowError) as exc:
        raise ValueError(f"{label} must be finite and positive") from exc
    if not math.isfinite(number) or number <= 0:
        raise ValueError(f"{label} must be finite and positive")
    return number


@dataclass(frozen=True)
class AdaptiveRadialPlan:
    policy: str
    peak_woc_mm: Range
    source_nominal_woc_mm: float
    source_peak_woc_mm: float
    source_deviation_ratio: float

    def selected(self, modeled_peak_woc_mm: float) -> dict:
        """Plan native values for a load-checked peak selected by the caller.

        The depth-first lower search bound is an automatic preference, not a
        user floor. The existing lighter-cut fallback may select below it, but
        may never exceed the original source peak or requested upper limit.
        Preserve mode never acquires ownership of native radial controls.
        """
        peak = _positive(modeled_peak_woc_mm, "Selected adaptive peak engagement")
        if peak > self.peak_woc_mm.maximum:
            raise ValueError("Selected adaptive peak engagement exceeds its available maximum")
        if self.policy == "preserve":
            if peak != self.source_peak_woc_mm:
                raise ValueError("Preserved adaptive peak engagement must remain unchanged")
            return {
                "radial_controls": "preserve",
                "nominal_woc_mm": self.source_nominal_woc_mm,
                "modeled_peak_woc_mm": peak,
            }
        nominal = peak / (1.0 + self.source_deviation_ratio)
        deviation = peak - nominal
        if not math.isfinite(nominal) or nominal <= 0 or deviation < 0:
            raise ValueError("Selected adaptive radial controls are outside the finite numeric range")
        return {
            "radial_controls": "optimize",
            "policy": self.policy,
            "nominal_woc_mm": nominal,
            "modeled_peak_woc_mm": peak,
            "load_deviation_mm": deviation,
            "source_nominal_woc_mm": self.source_nominal_woc_mm,
            "source_peak_woc_mm": self.source_peak_woc_mm,
            "source_deviation_ratio": self.source_deviation_ratio,
            "below_preferred_radial_band": peak < self.peak_woc_mm.minimum,
        }


def plan_adaptive_engagement(
    *,
    policy: str | None = None,
    cutter_diameter_mm: float,
    source_nominal_woc_mm: float,
    source_peak_woc_mm: float,
    max_woc_mm: float,
) -> AdaptiveRadialPlan:
    """Resolve either unchanged engagement or a bounded deeper/lighter search.

    Missing policy retains the existing preserve contract. Depth-first prefers
    5--25% nominal radial engagement while retaining the source peak/nominal
    deviation ratio. This is an optimization policy, not proof of constant
    engagement or an independently verified cutting limit. Peak engagement is
    always bounded by both the source peak and the user's maximum.

    A caller adopting an optimized result must write nominal optimalLoad AND
    the absolute loadDeviation returned by selected(), then verify the derived
    maximumLoad. Keeping an arbitrary old deviation expression does not imply
    that the modeled ratio or peak is preserved.
    """
    if policy is None:
        policy = "preserve"
    if policy not in ("preserve", "depth_first"):
        raise ValueError("adaptive_radial_policy must be preserve or depth_first")
    diameter = _positive(cutter_diameter_mm, "Cutter diameter")
    nominal = _positive(source_nominal_woc_mm, "Operation optimal load")
    peak = _positive(source_peak_woc_mm, "Operation maximumLoad peak")
    ceiling = _positive(max_woc_mm, "Maximum adaptive engagement")
    if nominal > diameter or peak > diameter:
        raise ValueError("Adaptive nominal and peak engagement cannot exceed cutter diameter")
    if peak < nominal:
        raise ValueError("Operation maximumLoad peak must be at least optimal load")
    ratio = (peak - nominal) / nominal
    multiplier = 1.0 + ratio
    if not math.isfinite(multiplier) or multiplier <= 0:
        raise ValueError("Adaptive peak/nominal deviation ratio is outside the finite numeric range")
    if policy == "preserve":
        if peak > ceiling:
            raise ValueError("The operation's peak engagement exceeds Max WOC; reduce native engagement or use depth_first")
        search = Range.fixed(peak)
    else:
        upper = min(peak, ceiling, .25 * diameter * multiplier)
        lower = min(upper, .05 * diameter * multiplier)
        if not math.isfinite(lower) or lower <= 0:
            raise ValueError("Adaptive radial search is outside the finite numeric range")
        search = Range(lower, upper)
    return AdaptiveRadialPlan(policy, search, nominal, peak, ratio)
