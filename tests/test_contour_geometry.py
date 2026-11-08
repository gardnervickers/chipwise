"""Geometric classification must establish cutter placement, not guess by name."""
from copy import deepcopy
import itertools
import math

import pytest

from fusion_addins.MymillCuttingData.contour_geometry import classify_finishing_contours


def circle(diameter=12.7127, *, inside=True, normal=None, edge_reversed=True,
           chain_reverted=False, center=None):
    center = center or [10, 20, 30]
    return {
        "type": "adsk::cam::ChainSelection", "open": False,
        "reverted": chain_reverted, "direction_resolved": True,
        "edges": [{
            "curve_type": "adsk::core::Circle3D", "radius_mm": diameter/2,
            "length_mm": math.pi*diameter, "center_mm": list(center),
            "normal": normal or [0, 0, 1], "edge_param_reversed": edge_reversed,
            "faces": [{"surface": "cylinder", "radius_mm": diameter/2,
                       "origin_mm": [center[0], center[1], center[2]-5],
                       "axis": [0, 0, 1], "inside": inside}],
        }],
    }


def classify(selections, **changes):
    return classify_finishing_contours(
        selections, **{
            "strategy": "contour2d", "roughing_passes": False,
            "compensation_type": "computer", "cutter_diameter_mm": 6.35,
            "cutter_family": "flat_end_mill", "tool_axis": [0, 0, 1],
            **changes,
        },
    )


def automatic_circle(*args, **kwargs):
    selection = circle(*args, **kwargs)
    selection.pop("direction_resolved")
    selection["placement_policy"] = "automatic_higher_cylinder"
    edge = selection["edges"][0]
    edge["faces"][0].update(axial_interval_from_circle_mm=[0, 7.7],
                            axial_interval_basis="trimmed_circular_boundaries")
    edge["faces"].append({"surface": "plane", "origin_mm": list(edge["center_mm"]),
                          "normal": [0, 0, 1]})
    return selection


def test_precision_bore_geometry_and_conservative_minimum_selector():
    out = classify([circle(19.558), circle(13.335), circle(12.7127)])
    assert out["status"] == "circular"
    assert out["side"] == "internal"
    assert out["controlling_selection_index"] == 2
    assert out["controlling_diameter_mm"] == 12.7127
    assert [c["diameter_mm"] for c in out["circles"]] == [19.558, 13.335, 12.7127]
    assert not out["incoming_stock_measured"] and not out["toolpath_center_measured"]


@pytest.mark.parametrize("normal_z,axis_z,edge_reverse,chain_reverse,cutter_side", [
    (*values, side)
    for values in itertools.product([-1, 1], [-1, 1], [False, True], [False, True])
    for side in ["right", "left"]
])
def test_chain_side_uses_geometry_direction_instead_of_cavity_label(
    normal_z, axis_z, edge_reverse, chain_reverse, cutter_side,
):
    # At the circle's +X point, normal cross radius gives the tangent. A right
    # offset is tangent cross tool axis. Its X sign tells whether it points into
    # or out of the circle; this vector construction independently sets expected
    # placement rather than using the helper's winding expression.
    tangent_y = normal_z
    if edge_reverse:
        tangent_y *= -1
    if chain_reverse:
        tangent_y *= -1
    offset_x = tangent_y * axis_z
    if cutter_side == "left":
        offset_x *= -1
    internal = offset_x < 0
    selection = circle(inside=internal, normal=[0, 0, normal_z],
                       edge_reversed=edge_reverse, chain_reverted=chain_reverse)
    out = classify([selection], tool_axis=[0, 0, axis_z], cutter_side=cutter_side)
    assert out["status"] == "circular"
    assert out["side"] == ("internal" if internal else "external")


def test_reversed_chain_cannot_borrow_the_cavity_label_as_placement_proof():
    out = classify([circle(chain_reverted=True)])
    assert out["status"] == "unresolved"
    assert out["reason"] == "chain_tool_side_conflicts_with_cylinder_surface"
    assert out["circles"] == []


def test_mixed_circle_sides_do_not_invent_a_shared_multiplier():
    out = classify([circle(), circle(inside=False, edge_reversed=False)])
    assert out["status"] == "unresolved"
    assert out["reason"] == "mixed_internal_and_external_circles"


def test_known_line_perimeter_keeps_linear_feed_without_requiring_circle_evidence():
    out = classify([{"type": "chain", "edges": [{"curve_type": "line"} for _ in range(4)]}],
                   tool_axis=None)
    assert out["status"] == "linear"
    assert out["reason"] == "no_constant_radius_circle"
    assert "controlling_diameter_mm" not in out


def test_line_and_circle_chain_is_not_a_single_constant_radius():
    selection = circle()
    selection["edges"].append({"curve_type": "line"})
    assert classify([selection])["reason"] == "mixed_or_non_circular_result_geometry"


def test_arc_and_multi_edge_circle_approximations_are_not_certified():
    selection = circle()
    selection["edges"][0]["curve_type"] = "adsk::core::Arc3D"
    assert classify([selection])["reason"] == "mixed_or_non_circular_result_geometry"
    selection = circle()
    selection["edges"].append(deepcopy(selection["edges"][0]))
    assert classify([selection])["reason"] == "requires_single_complete_circle_per_chain"


@pytest.mark.parametrize("key,value", [("open", True), ("open", None), ("reverted", None), ("reverted", 0)])
def test_circle_requires_explicit_closed_chain_and_boolean_direction(key, value):
    selection = circle(); selection[key] = value
    assert classify([selection])["reason"] == "requires_known_closed_chain_direction"


@pytest.mark.parametrize("key,value", [
    ("radius_mm", 0), ("radius_mm", True), ("radius_mm", float("nan")),
    ("radius_mm", float("inf")), ("normal", [0, 0, 0]),
    ("center_mm", [0, float("nan"), 0]), ("edge_param_reversed", None),
])
def test_missing_or_invalid_circle_geometry_is_not_repaired(key, value):
    selection = circle(); selection["edges"][0][key] = value
    assert classify([selection])["status"] == "unresolved"


@pytest.mark.parametrize("value", [None, 1, float("inf"), -1])
def test_underlying_circle_must_also_prove_a_complete_edge(value):
    selection = circle(); selection["edges"][0]["length_mm"] = value
    assert classify([selection])["reason"] == "edge_does_not_prove_complete_circle"


def test_oblique_circle_is_not_converted_as_a_planar_tool_normal_circle():
    out = classify([circle(normal=[0, 1, 1])])
    assert out["reason"] == "circle_not_normal_to_tool_axis"


@pytest.mark.parametrize("key,value", [
    ("radius_mm", 100), ("origin_mm", [12, 20, 25]),
    ("axis", [1, 0, 0]), ("inside", None),
])
def test_adjacent_cylinder_must_match_radius_axis_origin_and_orientation(key, value):
    selection = circle(); selection["edges"][0]["faces"][0][key] = value
    assert classify([selection])["reason"] == "matching_cylinder_unavailable"


def test_contradictory_matching_cylinders_are_ambiguous():
    selection = circle()
    face = deepcopy(selection["edges"][0]["faces"][0]); face["inside"] = False
    selection["edges"][0]["faces"].append(face)
    assert classify([selection])["reason"] == "ambiguous_cylinder_orientation"


@pytest.mark.parametrize("changes,reason", [
    ({"roughing_passes": None}, "requires_explicit_finish_only_contour"),
    ({"roughing_passes": True}, "requires_explicit_finish_only_contour"),
    ({"strategy": "bore"}, "requires_explicit_finish_only_contour"),
    ({"compensation_type": "wear"}, "requires_computer_compensation"),
    ({"cutter_family": "bullnose_end_mill"}, "requires_constant_diameter_flat_cutter"),
    ({"cutter_diameter_mm": 0}, "invalid_cutter_diameter"),
    ({"tool_axis": None}, "tool_axis_unavailable"),
    ({"cutter_side": "inside"}, "unknown_chain_relative_cutter_side"),
])
def test_unestablished_operation_assumptions_are_explicit(changes, reason):
    out = classify([circle()], **changes)
    assert out["status"] in {"unresolved", "unsupported"}
    assert out["reason"] == reason


def test_internal_diameter_must_exceed_the_cutter():
    assert classify([circle(6.35)])["reason"] == "internal_circle_does_not_clear_cutter"


@pytest.mark.parametrize("selections", [[], None, "circle", [{"type": "chain"}], [{"type": "chain", "edges": 2}]])
def test_missing_or_malformed_result_selections_return_diagnostics(selections):
    assert classify(selections)["status"] == "unresolved"


def test_fingerprint_is_deterministic_covers_geometry_and_never_mutates_input():
    selections = [circle()]; before = deepcopy(selections)
    first = classify(selections)
    assert selections == before
    assert classify(deepcopy(selections))["fingerprint"] == first["fingerprint"]
    selections[0]["edges"][0]["center_mm"][0] += 1
    assert classify(selections)["fingerprint"] != first["fingerprint"]
    assert classify(before, cutter_diameter_mm=6)["fingerprint"] != first["fingerprint"]
    assert classify(before, cutter_side="left")["fingerprint"] != first["fingerprint"]


def test_invalid_nan_evidence_has_stable_json_safe_refusal_fingerprint():
    selection = circle(); selection["edges"][0]["radius_mm"] = float("nan")
    assert classify([selection])["fingerprint"] == classify(deepcopy([selection]))["fingerprint"]


def test_raw_edge_parity_without_resolved_direction_is_not_placement_proof():
    selection = circle(); selection.pop("direction_resolved")
    assert classify([selection])["reason"] == "initial_chain_placement_unresolved"


@pytest.mark.parametrize("normal,edge_reversed", [([0, 0, 1], False), ([0, 0, -1], False), ([0, 0, 1], True)])
def test_automatic_unique_higher_cylinder_proves_internal_placement_despite_raw_winding(normal, edge_reversed):
    selection = automatic_circle(normal=normal, edge_reversed=edge_reversed)
    out = classify([selection], cutter_side="left")
    assert out["status"] == "circular" and out["side"] == "internal"
    assert out["circles"][0]["placement_basis"] == "automatic_outside_unique_higher_cylinder"
    assert out["circles"][0]["chain_winding"] is None
    assert not out["toolpath_center_measured"]


def test_automatic_unique_higher_outer_cylinder_proves_external_placement():
    selection = automatic_circle(inside=False)
    out = classify([selection])
    assert out["status"] == "circular" and out["side"] == "external"


def test_automatic_material_side_requires_unreverted_chain():
    assert classify([automatic_circle(chain_reverted=True)])["reason"] == "automatic_higher_cylinder_requires_unreverted_chain"


@pytest.mark.parametrize("bounds", [None, [], [0], [0, 0], [-1, 5], [1, 5], [0, -1], [0, float("nan")], [False, 5]])
def test_automatic_material_side_requires_trimmed_cylinder_starting_at_circle_and_rising_above(bounds):
    selection = automatic_circle()
    selection["edges"][0]["faces"][0]["axial_interval_from_circle_mm"] = bounds
    out = classify([selection])
    assert out["status"] == "unresolved"
    assert out["reason"] in {"automatic_higher_cylinder_requires_trimmed_axial_bounds", "automatic_higher_cylinder_not_above_circle_boundary"}


@pytest.mark.parametrize("basis", [None, "world_bbox", "unbounded_cylinder_origin"])
def test_automatic_material_side_does_not_substitute_bounding_boxes_for_trimmed_cylinder(basis):
    selection = automatic_circle()
    selection["edges"][0]["faces"][0]["axial_interval_basis"] = basis
    assert classify([selection])["reason"] == "automatic_higher_cylinder_requires_trimmed_axial_bounds"


@pytest.mark.parametrize("normal,origin", [
    ([1, 0, 0], [10, 20, 30]), ([0, 1, 1], [10, 20, 30]),
    (None, [10, 20, 30]), ([0, 0, 1], None),
    ([0, 0, 1], [10, 20, 31]),
])
def test_automatic_material_side_requires_horizontal_plane_at_same_boundary(normal, origin):
    selection = automatic_circle()
    selection["edges"][0]["faces"][1].update(normal=normal, origin_mm=origin)
    out = classify([selection])
    assert out["status"] == "unresolved"
    assert out["reason"] in {"automatic_higher_cylinder_requires_horizontal_boundary_plane", "automatic_higher_cylinder_plane_not_at_circle"}


@pytest.mark.parametrize("change", ["no_plane", "extra_plane", "unknown_face", "extra_cylinder"])
def test_automatic_material_side_refuses_unknown_or_ambiguous_adjacent_faces(change):
    selection = automatic_circle()
    faces = selection["edges"][0]["faces"]
    if change == "no_plane":
        faces.pop()
    elif change == "extra_plane":
        faces.append(deepcopy(faces[1]))
    elif change == "unknown_face":
        faces.append({"surface": "cone"})
    else:
        faces.append(deepcopy(faces[0]))
    assert classify([selection])["reason"] == "automatic_higher_cylinder_requires_unique_adjacent_faces"


def test_automatic_material_witness_is_fingerprinted_and_not_mutated():
    selection = automatic_circle(); before = deepcopy(selection)
    out = classify([selection])
    assert selection == before
    selection["edges"][0]["faces"][0]["axial_interval_from_circle_mm"][1] += 1
    assert classify([selection])["fingerprint"] != out["fingerprint"]


def test_an_unknown_placement_policy_does_not_fall_back_to_parity():
    selection = circle(); selection["placement_policy"] = "guess_cavity"
    assert classify([selection])["reason"] == "unknown_chain_placement_policy"
