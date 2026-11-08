"""Classify normalized finishing selections without importing Fusion's SDK.

The adapter collects *result* ChainSelection edges for feature geometry. When
automatic placement is used, its adjacent-face witness must come from the first
input edge that defines initial placement and geometrically match that result
circle. Lengths and points are millimeters; normals and axes are unitless.
No selection or operation is changed here.

Correctness model: with ``automatic_higher_cylinder`` placement, Fusion's
documented unreverted initial chain placement is outside the higher adjacent
face. A unique coaxial cylinder starting at the selected circle and extending
above it, paired only with a horizontal plane at that circle, establishes that
higher face and its material/air side. This does not infer side from a cavity
label alone. A separate explicit resolved-direction witness can instead use
chain winding and left/right cutter offset, with the cylinder as a cross-check.

Raw BRep edge direction plus ChainSelection.isReverted is NOT a resolved chain
direction: Fusion's automatic initial placement can reverse it. In particular,
the same isReverted and compensation values can accompany opposite raw circle
normals on valid internal bores. The parity path therefore requires the adapter
to supply ``direction_resolved=True`` from independent resolved-path evidence.

Requiring a single complete Circle3D edge per chain, parallel tool orientation,
matching cylinder, flat cutter, and uniform side is conservative classification
policy. Other geometries can be machined correctly, but this helper does not
invent a fixed circular-feed conversion for them. Input provenance/placement
must be supplied by the adapter; names and nominal hole dimensions are not proof.
"""
from __future__ import annotations

import hashlib
import json
import math
from collections.abc import Mapping, Sequence


SCHEMA_VERSION = 1
SOURCE = "fusion_result_contour_geometry"
_CIRCLE = {"circle", "Circle3D", "adsk::core::Circle3D"}
_LINE = {"line", "Line3D", "adsk::core::Line3D"}
_CHAIN = {"chain", "ChainSelection", "adsk::cam::ChainSelection"}


def _canonical(value):
    """Keep invalid evidence fingerprintable, without accepting it as geometry."""
    if isinstance(value, Mapping):
        return {str(k): _canonical(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [_canonical(v) for v in value]
    if isinstance(value, float) and not math.isfinite(value):
        return {"invalid_float": repr(value)}
    if value is None or isinstance(value, (str, int, float, bool)):
        return value
    return {"unsupported_type": type(value).__name__}


def _number(value, *, positive=False):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    try:
        value = float(value)
    except (ValueError, OverflowError):
        return None
    return value if math.isfinite(value) and (not positive or value > 0) else None


def _vector(value, *, normalize=False):
    if not isinstance(value, (list, tuple)) or len(value) != 3:
        return None
    vector = [_number(x) for x in value]
    if any(x is None for x in vector):
        return None
    if normalize:
        length = math.hypot(*vector)
        if length <= 0 or not math.isfinite(length):
            return None
        vector = [x / length for x in vector]
    return vector


def _dot(a, b):
    return sum(x*y for x, y in zip(a, b))


def _close(a, b):
    if not math.isfinite(a) or not math.isfinite(b):
        return False
    return abs(a-b) <= max(1e-6, max(abs(a), abs(b))*1e-7)


def classify_finishing_contours(
    selections,
    *,
    strategy,
    roughing_passes,
    compensation_type,
    cutter_diameter_mm,
    cutter_family,
    tool_axis,
    cutter_side="right",
):
    """Return explicit geometry evidence or an unresolved classification.

    Each normalized selection has ``type``, ``open``, ``reverted`` and ``edges``.
    Circle edges require ``curve_type``, ``radius_mm``, ``center_mm``, ``normal``,
    ``edge_param_reversed``, ``length_mm`` and ``faces``. A matching cylinder face
    needs ``surface='cylinder'``, ``radius_mm``, ``origin_mm``, ``axis``, ``inside``.

    For automatic placement, set selection ``placement_policy`` to
    ``automatic_higher_cylinder``. The matching cylinder must also contain
    ``axial_interval_from_circle_mm=[0, positive]`` along the tool axis, with
    ``axial_interval_basis='trimmed_circular_boundaries'``. Its only neighboring
    face must be a plane with ``origin_mm`` and ``normal`` at the circle level.
    The faces must be the first input edge's adjacent faces; an unrelated
    coaxial cylinder elsewhere in the model is not placement evidence.
    These are measured trimmed-face bounds, not an unbounded cylinder's origin
    or an oblique world-axis bounding box.

    ``cutter_side`` is used only for independently resolved chain direction,
    never to choose a side merely because it agrees with a cylindrical face.
    The function deliberately does not infer incoming radial stock or cut depth.
    The fingerprint covers all supplied source evidence, including refusal cases.
    """
    evidence = {
        "selections": selections, "strategy": strategy,
        "roughing_passes": roughing_passes, "compensation_type": compensation_type,
        "cutter_diameter_mm": cutter_diameter_mm, "cutter_family": cutter_family,
        "tool_axis": tool_axis, "cutter_side": cutter_side,
    }
    encoded = json.dumps(_canonical(evidence), sort_keys=True, separators=(",", ":"), allow_nan=False)
    result = {
        "schema_version": SCHEMA_VERSION, "source": SOURCE,
        "status": "unresolved", "reason": None, "circles": [],
        "fingerprint": hashlib.sha256(encoded.encode()).hexdigest(),
        "incoming_stock_measured": False, "toolpath_center_measured": False,
    }

    def stop(reason, *, status="unresolved"):
        return {**result, "status": status, "reason": reason}

    if strategy != "contour2d" or roughing_passes is not False:
        return stop("requires_explicit_finish_only_contour", status="unsupported")
    if compensation_type != "computer":
        return stop("requires_computer_compensation", status="unsupported")
    if cutter_family not in {"flat", "flat_end_mill", "flat end mill"}:
        return stop("requires_constant_diameter_flat_cutter", status="unsupported")
    diameter = _number(cutter_diameter_mm, positive=True)
    if diameter is None:
        return stop("invalid_cutter_diameter")
    if cutter_side not in {"right", "left"}:
        return stop("unknown_chain_relative_cutter_side")
    if not isinstance(selections, Sequence) or isinstance(selections, (str, bytes)) or not selections:
        return stop("no_result_selections")
    if any(not isinstance(s, Mapping) or s.get("type") not in _CHAIN for s in selections):
        return stop("unsupported_selection_type")
    if any(not isinstance(s.get("edges"), (list, tuple)) for s in selections):
        return stop("missing_result_edges")
    edges = [e for s in selections for e in s.get("edges", [])]
    if not edges or any(not isinstance(e, Mapping) for e in edges):
        return stop("missing_result_edges")
    if all(e.get("curve_type") in _LINE for e in edges):
        return stop("no_constant_radius_circle", status="linear")
    if not all(e.get("curve_type") in _CIRCLE for e in edges):
        return stop("mixed_or_non_circular_result_geometry")
    axis = _vector(tool_axis, normalize=True)
    if axis is None:
        return stop("tool_axis_unavailable")

    circles = []
    for index, selection in enumerate(selections):
        if selection.get("open") is not False or type(selection.get("reverted")) is not bool:
            return stop("requires_known_closed_chain_direction")
        chain_edges = selection.get("edges")
        if not isinstance(chain_edges, (list, tuple)) or len(chain_edges) != 1:
            return stop("requires_single_complete_circle_per_chain")
        edge = chain_edges[0]
        radius = _number(edge.get("radius_mm"), positive=True)
        length = _number(edge.get("length_mm"), positive=True)
        center = _vector(edge.get("center_mm"))
        normal = _vector(edge.get("normal"), normalize=True)
        reversed_edge = edge.get("edge_param_reversed")
        if radius is None or center is None or normal is None or type(reversed_edge) is not bool:
            return stop("missing_circle_geometry_or_direction")
        if not math.isfinite(radius*2):
            return stop("invalid_circle_diameter")
        if length is None or not _close(length, 2*math.pi*radius):
            return stop("edge_does_not_prove_complete_circle")
        alignment = _dot(normal, axis)
        if abs(alignment) < 1-1e-8:
            return stop("circle_not_normal_to_tool_axis")
        winding = (1 if alignment > 0 else -1) * (-1 if reversed_edge else 1)
        winding *= -1 if selection["reverted"] else 1
        faces = edge.get("faces")
        if not isinstance(faces, (list, tuple)):
            return stop("matching_cylinder_unavailable")
        matching_cylinders = []
        for face in faces:
            if not isinstance(face, Mapping) or face.get("surface") != "cylinder":
                continue
            face_radius = _number(face.get("radius_mm"), positive=True)
            origin = _vector(face.get("origin_mm"))
            cylinder_axis = _vector(face.get("axis"), normalize=True)
            if face_radius is None or origin is None or cylinder_axis is None:
                continue
            if not _close(face_radius, radius) or abs(_dot(cylinder_axis, axis)) < 1-1e-8:
                continue
            delta = [c-o for c, o in zip(center, origin)]
            projection = _dot(delta, cylinder_axis)
            distance = math.hypot(*(d-projection*a for d, a in zip(delta, cylinder_axis)))
            if not math.isfinite(distance) or distance > max(1e-6, radius*1e-7):
                continue
            if type(face.get("inside")) is not bool:
                continue
            matching_cylinders.append(face)
        if not matching_cylinders:
            return stop("matching_cylinder_unavailable")
        orientations = [face["inside"] for face in matching_cylinders]
        if len(set(orientations)) != 1:
            return stop("ambiguous_cylinder_orientation")
        policy = selection.get("placement_policy")
        if policy == "automatic_higher_cylinder":
            if selection["reverted"]:
                return stop("automatic_higher_cylinder_requires_unreverted_chain")
            planes = [face for face in faces if isinstance(face, Mapping) and face.get("surface") == "plane"]
            if len(faces) != 2 or len(matching_cylinders) != 1 or len(planes) != 1:
                return stop("automatic_higher_cylinder_requires_unique_adjacent_faces")
            cylinder = matching_cylinders[0]
            bounds = cylinder.get("axial_interval_from_circle_mm")
            if cylinder.get("axial_interval_basis") != "trimmed_circular_boundaries":
                return stop("automatic_higher_cylinder_requires_trimmed_axial_bounds")
            if not isinstance(bounds, (list, tuple)) or len(bounds) != 2:
                return stop("automatic_higher_cylinder_requires_trimmed_axial_bounds")
            lower, upper = [_number(v) for v in bounds]
            tolerance = max(1e-6, radius*1e-7)
            if lower is None or upper is None or abs(lower) > tolerance or upper <= tolerance:
                return stop("automatic_higher_cylinder_not_above_circle_boundary")
            plane = planes[0]
            plane_origin = _vector(plane.get("origin_mm"))
            plane_normal = _vector(plane.get("normal"), normalize=True)
            if plane_origin is None or plane_normal is None or abs(_dot(plane_normal, axis)) < 1-1e-8:
                return stop("automatic_higher_cylinder_requires_horizontal_boundary_plane")
            plane_offset = _dot([o-c for o, c in zip(plane_origin, center)], axis)
            if not math.isfinite(plane_offset) or abs(plane_offset) > tolerance:
                return stop("automatic_higher_cylinder_plane_not_at_circle")
            internal = orientations[0]
            placement_basis = "automatic_outside_unique_higher_cylinder"
            resolved_winding = None
        else:
            if policy not in (None, "resolved_chain_direction"):
                return stop("unknown_chain_placement_policy")
            if selection.get("direction_resolved") is not True:
                return stop("initial_chain_placement_unresolved")
            internal = winding < 0 if cutter_side == "right" else winding > 0
            if orientations[0] != internal:
                return stop("chain_tool_side_conflicts_with_cylinder_surface")
            placement_basis = "resolved_chain_direction_and_tool_side_with_matching_cylinder"
            resolved_winding = "clockwise" if winding < 0 else "counterclockwise"
        side = "internal" if internal else "external"
        if internal and radius*2 <= diameter:
            return stop("internal_circle_does_not_clear_cutter")
        circles.append({
            "selection_index": index, "diameter_mm": radius*2,
            "center_mm": center, "normal": normal, "side": side,
            "chain_winding": resolved_winding,
            "raw_edge_winding": "clockwise" if winding < 0 else "counterclockwise",
            "placement_basis": placement_basis,
        })
    sides = {c["side"] for c in circles}
    if len(sides) != 1:
        return stop("mixed_internal_and_external_circles")
    controlling = min(circles, key=lambda c: c["diameter_mm"])
    return {
        **result, "status": "circular", "reason": "verified_constant_radius_selections",
        "circles": circles, "side": controlling["side"],
        "controlling_diameter_mm": controlling["diameter_mm"],
        "controlling_selection_index": controlling["selection_index"],
        "cutter_diameter_mm": diameter, "chain_relative_cutter_side": cutter_side,
    }
