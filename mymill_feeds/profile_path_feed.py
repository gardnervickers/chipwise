"""A common native helix feed bounded by every declared contact circle.

Only path kinematics are combined here. The native calculator owns the cutting
model and each circle conversion; this adapter does not reconstruct stock.
"""
from __future__ import annotations

import math

from .native_backend import _raise, dispatch


def select_helical_feed(*, feed_mm_min, contour_diameters_mm, cutter_diameter_mm,
                        side, axial_pitch_mm_per_orbit, max_feed_mm_min):
    diameters = []
    for value in contour_diameters_mm:
        if (isinstance(value, bool) or not isinstance(value, (int, float))
                or not math.isfinite(value) or value <= 0):
            raise ValueError("Contact diameters must be finite and positive")
        if value not in diameters:
            diameters.append(value)
    if not diameters:
        raise ValueError("At least one contact circle is required")
    candidates = []
    for diameter in diameters:
        answer = dispatch("helical_circular_feed", {
            "feed_mm_min": feed_mm_min, "input_reference": "contour_xy",
            "contour_diameter_mm": diameter, "cutter_diameter_mm": cutter_diameter_mm,
            "side": side, "axial_pitch_mm_per_orbit": axial_pitch_mm_per_orbit,
            "max_feed_mm_min": max_feed_mm_min,
        })
        if not answer["ok"]:
            _raise(answer["error"])
        candidates.append(answer["result"])
    index = min(range(len(candidates)), key=lambda i: candidates[i]["tool_center_3d_feed_mm_min"])
    selected = dict(candidates[index])
    common = selected["tool_center_3d_feed_mm_min"]
    selected.update(
        controlling_circle_index=index, candidate_contact_diameters_mm=diameters,
        shared_feed_scope="maximum_reference_contour_xy_advance_across_declared_circles",
        cutting_data_floor_scope="modeled_reference_cut",
        contour_xy_feed_by_circle_mm_min=[
            common / candidate["applied_multiplier"] for candidate in candidates],
    )
    return selected
