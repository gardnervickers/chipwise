"""Bounded facing alternatives, selected by an explicit raster estimate.

The callback owns cut feasibility.  This module never relaxes its depth/width
bounds or cutting-data limits, and does not infer engagement from a rectangle.
"""
from __future__ import annotations

import math
from dataclasses import asdict, dataclass
from typing import Any, Callable

from .models import Range


def _number(value: float, name: str, *, zero: bool = False) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise ValueError(f"{name} must be finite and {'nonnegative' if zero else 'positive'}")
    if not math.isfinite(value) or (value < 0 if zero else value <= 0):
        raise ValueError(f"{name} must be finite and {'nonnegative' if zero else 'positive'}")
    return float(value)


@dataclass(frozen=True)
class FacingRaster:
    """Declared rectangular centerline travel, all lengths in millimeters.

    ``stroke_length_mm`` includes approach/exit travel along each stripe.
    ``crossfeed_span_mm`` is the distance between the first and last stripe
    centerlines, not the stock width.  ``link_length_mm`` is additional travel
    per row transition (for example a return stroke), beyond transverse travel.

    The caller establishes this geometry and ensures actual peak engagement is
    represented by the callback's WOC.  In particular, a cutter-wide first stripe
    cannot be justified by a small nominal stepover.  Estimated travel is all
    charged at the selected cutting feed: acceleration, rapid speeds, lead arcs,
    fixture clearance and Fusion's actual pass placement are not simulated.
    """

    stroke_length_mm: float
    crossfeed_span_mm: float
    link_length_mm: float = 0.0

    def __post_init__(self) -> None:
        _number(self.stroke_length_mm, "Facing stroke length")
        _number(self.crossfeed_span_mm, "Facing crossfeed span", zero=True)
        _number(self.link_length_mm, "Facing link length", zero=True)


def estimate_raster_time(
    *, total_depth_mm: float, doc_mm: float, woc_mm: float,
    feed_mm_min: float, raster: FacingRaster,
) -> dict[str, float | int]:
    """Estimate finite raster traversal time; this is not a validity check."""
    total = _number(total_depth_mm, "Facing removal depth")
    depth = _number(doc_mm, "Facing stepdown")
    width = _number(woc_mm, "Facing engagement")
    feed = _number(feed_mm_min, "Facing feed")
    levels = max(1, math.ceil(total / depth - 1e-9))
    intervals = max(0, math.ceil(raster.crossfeed_span_mm / width - 1e-9))
    rows = intervals + 1
    distance = levels * (
        rows * raster.stroke_length_mm + raster.crossfeed_span_mm
        + intervals * raster.link_length_mm
    )
    return {"estimated_time_s": distance / feed * 60.0,
            "estimated_distance_mm": distance, "depth_levels": levels,
            "rows_per_level": rows}


def _depths(bounds: Range, total: float | None) -> list[float]:
    values = [bounds.maximum, bounds.minimum]
    if total is None:
        values.extend(bounds.maximum - bounds.span * index / 8 for index in range(1, 8))
    else:
        first = max(1, math.ceil(total / bounds.maximum - 1e-9))
        # Equal depths avoid a nearly empty final depth level.  The endpoints
        # remain candidates, so these preferences never narrow the hard bounds.
        for levels in range(first, first + 16):
            depth = total / levels
            if bounds.minimum <= depth <= bounds.maximum:
                values.append(depth)
    return sorted(set(values), reverse=True)


def calculate_facing_preferred(
    solve: Callable[[Range, Range], Any], *, doc_mm: Range, woc_mm: Range,
    total_depth_mm: float | None = None, raster: FacingRaster | None = None,
    max_solves: int = 96,
) -> tuple[Any, dict[str, Any]]:
    """Retain the MRR baseline and compare bounded, validated alternatives.

    ``solve(depth_range, width_range)`` must apply the original chip, speed,
    machine and load constraints and return an outcome with ``result`` or None.
    Exceptions propagate.  No failed outcome becomes a candidate.  A result
    outside the requested ranges is a callback contract error, not a reason to
    silently clamp or accept it.

    With both removal depth and declared raster geometry, minimize estimated
    raster traversal time among tested feasible cuts.  Without that estimate,
    prefer the deepest tested feasible cut.  Neither policy proves a global
    optimum, physical entry clearance or actual machining time.
    """
    for bounds, name in ((doc_mm, "Facing depth"), (woc_mm, "Facing width")):
        _number(bounds.minimum, name + " minimum")
        _number(bounds.maximum, name + " maximum")
    total = None if total_depth_mm is None else _number(total_depth_mm, "Facing removal depth")
    if isinstance(max_solves, bool) or not isinstance(max_solves, int) or not 1 <= max_solves <= 96:
        raise ValueError("Facing solve budget must be an integer from 1 to 96")
    if raster is not None and not isinstance(raster, FacingRaster):
        raise ValueError("Facing raster must be a FacingRaster declaration")
    timed = raster is not None and total is not None
    trials: list[dict[str, Any]] = []
    candidates: list[tuple[Any, dict[str, Any]]] = []
    outcomes: dict[tuple[float, float, float, float], Any] = {}

    def trial(depth: Range, width: Range, source: str) -> Any | None:
        key = (depth.minimum, depth.maximum, width.minimum, width.maximum)
        if key in outcomes:
            return outcomes[key]
        if len(trials) >= max_solves:
            return None
        outcome = solve(depth, width)
        outcomes[key] = outcome
        result = outcome.result
        record: dict[str, Any] = {
            "source": source, "doc_range_mm": asdict(depth),
            "woc_range_mm": asdict(width), "found": result is not None,
        }
        trials.append(record)
        if result is None:
            return outcome
        d = _number(result.doc_mm, "Solver stepdown")
        w = _number(result.woc_mm, "Solver engagement")
        f = _number(result.feed_mm_min, "Solver feed")
        tolerance = 1e-8
        if (getattr(result, "valid", True) is not True
                or d < depth.minimum - tolerance or d > depth.maximum + tolerance
                or w < width.minimum - tolerance or w > width.maximum + tolerance):
            raise RuntimeError("Facing solver returned an invalid cut or a cut outside its requested bounds")
        record.update(doc_mm=d, woc_mm=w, feed_mm_min=f)
        if timed:
            record.update(estimate_raster_time(total_depth_mm=total, doc_mm=d,
                                             woc_mm=w, feed_mm_min=f, raster=raster))
        candidates.append((outcome, record))
        return outcome

    baseline = trial(doc_mm, woc_mm, "mrr_baseline")
    for depth in _depths(doc_mm, total):
        outcome = trial(Range.fixed(depth), woc_mm, "fixed_depth")
        if not timed or woc_mm.is_fixed or raster.crossfeed_span_mm == 0:
            continue
        # MRR's continuous-width answer can sit just beyond a raster row-count
        # boundary.  Probe nearby boundaries instead of assigning a depth bonus.
        result = outcome.result if outcome is not None else None
        anchor = result.woc_mm if result is not None else woc_mm.maximum
        intervals = max(1, math.ceil(raster.crossfeed_span_mm / anchor - 1e-9))
        widths = [raster.crossfeed_span_mm / n
                  for n in (max(1, intervals - 1), intervals, intervals + 1)]
        if result is None:
            widths.append(woc_mm.minimum)
        for width in sorted(set(widths), reverse=True):
            if woc_mm.minimum <= width <= woc_mm.maximum:
                trial(Range.fixed(depth), Range.fixed(width), "raster_width_boundary")

    if timed:
        best = min(candidates, key=lambda c: (c[1]["estimated_time_s"],
                   c[1]["depth_levels"], c[1]["rows_per_level"], -c[1]["doc_mm"])) if candidates else None
    else:
        best = max(candidates, key=lambda c: c[1]["doc_mm"]) if candidates else None
    selected = best[1] if best else None
    info = {
        "policy": "facing_raster_traverse_time" if timed else "maximum_depth_first",
        "total_depth_mm": total, "raster": asdict(raster) if raster is not None else None,
        "selected_source": selected["source"] if selected else None,
        "selected_mm": selected["doc_mm"] if selected else None,
        "estimated_time_s": selected.get("estimated_time_s") if selected else None,
        "baseline_estimated_time_s": trials[0].get("estimated_time_s"),
        "global_optimality_proven": False, "entry_engagement_verified": False,
        "cost_basis": "all_declared_raster_travel_at_cutting_feed" if timed else "unavailable",
        "solve_budget": max_solves, "solves": len(trials), "trials": trials,
    }
    return (best[0] if best else baseline), info
