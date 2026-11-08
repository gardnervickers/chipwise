"""Native collector contracts using SDK-shaped ducks, without importing adsk."""
from copy import deepcopy
import math
from types import SimpleNamespace as NS

import pytest

from fusion_addins.MymillCuttingData import geometry_context as collector
from fusion_addins.MymillCuttingData.contour_geometry import classify_finishing_contours
from fusion_addins.MymillCuttingData.path_feed_context import selected_path_feed_context


class Collection(list):
    @property
    def count(self):
        return len(self)

    def item(self, index):
        return self[index]


class Vector:
    def __init__(self, x=0, y=0, z=0):
        self.x, self.y, self.z = x, y, z


class Matrix:
    def __init__(self, values=None):
        self.values = values or [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]

    def asArray(self):
        return list(self.values)


class Castable:
    @classmethod
    def cast(cls, value):
        return value if isinstance(value, cls) else None


class Circle(Castable):
    objectType = "adsk::core::Circle3D"

    def __init__(self, radius=.635635, center=None, normal=None):
        self.radius = radius
        self.center = center or Vector(1, 2, 3)
        self.normal = normal or Vector(0, 0, 1)


class Cylinder(Castable):
    objectType = "adsk::core::Cylinder"

    def __init__(self, radius=.635635, origin=None, axis=None):
        self.radius = radius
        self.origin = origin or Vector(1, 2, 2.5)
        self.axis = axis or Vector(0, 0, 1)


class Plane(Castable):
    objectType = "adsk::core::Plane"

    def __init__(self, origin=None, normal=None):
        self.origin = origin or Vector(1, 2, 3)
        self.normal = normal or Vector(0, 0, 1)


class Line(Castable):
    objectType = "adsk::core::Line3D"

    def __init__(self, direction=None):
        self.direction = direction or Vector(0, 0, 1)


class UnknownCurve:
    objectType = "adsk::core::NurbsCurve3D"


class Edge(Castable):
    objectType = "adsk::fusion::BRepEdge"

    def __init__(self, geometry=None, faces=None, length=None):
        self.geometry = geometry or Circle()
        self.faces = Collection(faces or [])
        self.length = length if length is not None else 2*math.pi*self.geometry.radius
        self.isParamReversed = False


class Face:
    def __init__(self, geometry, edges=None, inside=False):
        self.geometry = geometry
        self.edges = Collection(edges or [])
        self.isParamReversed = inside


class Body(Castable):
    def __init__(self, faces, volume):
        self.faces = Collection(faces)
        self.volume = volume


class Occurrence(Castable):
    def __init__(self, bodies):
        self.bRepBodies = Collection(bodies)


class Contours:
    def __init__(self, chains=None):
        self.chains = Collection(chains or [])

    def getCurveSelections(self):
        return self.chains


class Parameters:
    def __init__(self, values):
        self.values = values

    def itemByName(self, name):
        if name not in self.values:
            return None
        value = self.values[name]
        return NS(value=value if isinstance(value, Contours) else NS(value=value))


SDK = NS(
    core=NS(Circle3D=Circle, Cylinder=Cylinder, Plane=Plane, Line3D=Line),
    fusion=NS(BRepEdge=Edge, BRepBody=Body, Occurrence=Occurrence),
    cam=NS(SetupStockModes=NS(RelativeBoxStock="relative", FixedBoxStock="fixed", SolidStock="solid")),
)


def contour_case():
    bottom, top = Edge(Circle()), Edge(Circle(center=Vector(1, 2, 3.77)))
    cylinder = Face(Cylinder(), [bottom, top], inside=True)
    plane = Face(Plane())
    initial = Edge(faces=[cylinder, plane])
    result = Edge(faces=[Face(UnknownCurve())])
    chain = NS(objectType="adsk::cam::ChainSelection", isOpen=False, isReverted=False,
               inputGeometry=[initial], value=[result])
    values = {"view_orientation_mode": "useWCS", "view_orientation_flipZ": False,
              "doRoughingPasses": False, "compensationType": "computer",
              "contours": Contours([chain]), "useStockToLeave": False,
              "surfaceSpeedOnArcs": False, "doMultipleFinishingPasses": False,
              "wallTaperAngle": 0, "slopeAngle": 0}
    operation = NS(strategy="contour2d", parameters=Parameters(values))
    setup = NS(workCoordinateSystem=Matrix())
    tool = {"type": "flat end mill", "unit": "millimeters", "geometry": {"DC": 6.35}}
    return operation, setup, tool, chain, cylinder, plane


def collect_contour(case, classify=classify_finishing_contours):
    return collector.collect_contour_geometry(*case[:3], SDK, classify)


def facing_case(mode="solid"):
    faces = []
    for axis, extent in enumerate([17, 10.5, 2.4]):
        for position in [0, extent]:
            normal = [0, 0, 0]; normal[axis] = 1
            origin = [0, 0, 0]; origin[axis] = position
            faces.append(Face(Plane(Vector(*origin), Vector(*normal))))
    body = Body(faces, 17*10.5*2.4)
    setup = NS(stockMode=mode, stockSolids=[body], workCoordinateSystem=Matrix())
    values = {"topHeight_value": 2.4, "bottomHeight_value": 2.2,
              "bottomHeight_mode": "from surface top", "useStockToLeave": False,
              "view_orientation_mode": "useWCS", "view_orientation_flipZ": False,
              "stockXLow": 0, "stockXHigh": 17, "stockYLow": 0, "stockYHigh": 10.5,
              "stockZLow": 0, "stockZHigh": 2.4, "passAngle": 0,
              "passExtension": 1.001, "stockOffset": 0, "direction": "both ways",
              "doFinishingStep": False, "extendEndPasses": False,
              "stockContours": Contours()}
    operation = NS(parameters=Parameters(values))
    return operation, setup, body


def collect_face(case):
    return collector.collect_facing_geometry(case[0], case[1], SDK)


def test_circle_collection_uses_result_geometry_and_first_input_adjacency_in_mm():
    case = contour_case(); captured = {}
    def record(selections, **kwargs):
        captured.update(selections=deepcopy(selections), kwargs=kwargs)
        return classify_finishing_contours(selections, **kwargs)
    out = collect_contour(case, record)
    assert out["status"] == "circular" and out["side"] == "internal"
    edge = captured["selections"][0]["edges"][0]
    assert edge["center_mm"] == [10, 20, 30]
    assert edge["radius_mm"] == pytest.approx(6.35635)
    assert edge["length_mm"] == pytest.approx(12.7127*math.pi)
    assert edge["faces"][0]["axial_interval_from_circle_mm"] == pytest.approx([0, 7.7])
    assert edge["faces"][0]["axial_interval_basis"] == "trimmed_circular_boundaries"
    assert edge["faces"][1]["surface"] == "plane"
    assert captured["kwargs"]["tool_axis"] == [0, 0, 1]
    assert case[3].value[0].faces[0].geometry.objectType.endswith("NurbsCurve3D")


def test_cutter_inches_are_converted_once():
    case = contour_case(); case[2].update(unit="inches", geometry={"DC": .25})
    assert collect_contour(case)["cutter_diameter_mm"] == pytest.approx(6.35)


def test_changed_first_input_material_faces_refuse_even_when_result_edge_faces_look_valid():
    case = contour_case()
    case[3].value[0].faces = Collection(case[3].inputGeometry[0].faces)
    case[3].inputGeometry[0].faces = Collection([Face(UnknownCurve())])
    assert collect_contour(case)["status"] == "unresolved"


def test_unknown_first_input_is_not_replaced_by_result_edge_adjacency():
    case = contour_case(); case[3].inputGeometry = []
    assert collect_contour(case)["reason"] == "matching_cylinder_unavailable"


@pytest.mark.parametrize("change", ["extra_plane", "raised_plane", "reverted", "wrong_cylinder"])
def test_ambiguous_or_changed_placement_evidence_refuses(change):
    case = contour_case()
    if change == "extra_plane":
        case[3].inputGeometry[0].faces.append(Face(Plane()))
    elif change == "raised_plane":
        case[5].geometry.origin.z += .1
    elif change == "reverted":
        case[3].isReverted = True
    else:
        case[4].geometry.origin.x += .1
    assert collect_contour(case)["status"] == "unresolved"


@pytest.mark.parametrize("change", ["unknown_curve", "short_circle", "off_axis_ring", "third_ring", "oblique_seam"])
def test_trim_proof_rejects_incomplete_or_unknown_cylinder_boundaries(change):
    case = contour_case(); edges = case[4].edges
    if change == "unknown_curve":
        edges.append(Edge(UnknownCurve(), length=.1))
    elif change == "short_circle":
        edges[1].length *= .5
    elif change == "off_axis_ring":
        edges[1].geometry.center.x += .1
    elif change == "third_ring":
        edges.append(Edge(Circle(center=Vector(1, 2, 4))))
    else:
        edges.append(Edge(Line(Vector(1, 0, 0)), length=.77))
    out = collect_contour(case)
    assert out["status"] == "unresolved"
    assert out["reason"] == "automatic_higher_cylinder_requires_trimmed_axial_bounds"


def test_axis_parallel_cylinder_seam_does_not_hide_two_complete_trim_rings():
    case = contour_case(); case[4].edges.append(Edge(Line(), length=.77))
    assert collect_contour(case)["status"] == "circular"


@pytest.mark.parametrize("name,value", [("view_orientation_mode", "coordinateSystem"), ("view_orientation_flipZ", True), ("view_orientation_flipZ", None)])
def test_non_setup_or_unknown_tool_orientation_is_unresolved(name, value):
    case = contour_case(); case[0].parameters.values[name] = value
    assert collect_contour(case)["reason"] == "tool_axis_unavailable"


@pytest.mark.parametrize("name,value,reason", [
    ("surfaceSpeedOnArcs", True, "circular_feed_already_owned_by_cam"),
    ("doMultipleFinishingPasses", True, "multiple_radial_finishing_passes_need_separate_geometry"),
    ("wallTaperAngle", 1, "varying_radius_contour_needs_separate_geometry"),
    ("slopeAngle", 2, "varying_radius_contour_needs_separate_geometry"),
])
def test_native_controls_that_change_feed_reference_or_radius_are_not_ignored(name, value, reason):
    case = contour_case(); case[0].parameters.values[name] = value
    assert collect_contour(case) == {"status": "unsupported", "reason": reason}


def test_outgoing_stock_changes_contact_diameter_without_relabeling_selected_geometry():
    case = contour_case(); case[0].parameters.values.update(useStockToLeave=True, stockToLeave=.01)
    out = collect_contour(case)
    assert out["controlling_diameter_mm"] == pytest.approx(12.7127)
    assert out["contact_diameter_mm"] == pytest.approx(12.5127)
    assert out["outgoing_radial_stock_mm"] == pytest.approx(.1)


@pytest.mark.parametrize("stock", [True, None, float("nan"), float("inf")])
def test_unknown_outgoing_stock_does_not_invent_contact_geometry(stock):
    case = contour_case(); case[0].parameters.values.update(useStockToLeave=True, stockToLeave=stock)
    assert collect_contour(case) == {"status": "unresolved", "reason": "outgoing_radial_stock_unavailable"}


@pytest.mark.parametrize("mode", ["solid", "relative", "fixed"])
def test_actual_rectangular_stock_produces_bounded_raster_estimate(mode):
    out = collect_face(facing_case(mode))
    assert out["cut_depth_mm"] == pytest.approx(2)
    assert out["stock_size_mm"] == pytest.approx([170, 105])
    assert out["raster"]["stroke_length_mm"] == pytest.approx(190.02)
    assert out["raster"]["crossfeed_span_mm"] == pytest.approx(105)
    assert out["raster"]["link_length_mm"] == 0
    assert not out["entry_engagement_verified"]


def test_solid_stock_occurrence_is_resolved_to_its_single_body():
    case = facing_case(); case[1].stockSolids = [Occurrence([case[2]])]
    assert collect_face(case)["raster"] is not None


def test_same_volume_different_box_shape_cannot_borrow_native_stock_spans():
    case = facing_case()
    # Double X and halve Y preserves volume but describes a different rectangle.
    case[2].faces[1].geometry.origin.x *= 2
    case[2].faces[3].geometry.origin.y /= 2
    assert collect_face(case)["reason"] == "non_box_facing_stock"


@pytest.mark.parametrize("change", ["unknown_mode", "non_planar", "five_faces", "wrong_volume", "two_bodies", "unaligned_face", "unknown_solid"])
def test_a_bounding_box_does_not_establish_solid_box_stock(change):
    case = facing_case()
    if change == "unknown_mode":
        case[1].stockMode = "bounding-box-only"
    elif change == "non_planar":
        case[2].faces[0].geometry = UnknownCurve()
    elif change == "five_faces":
        case[2].faces.pop()
    elif change == "wrong_volume":
        case[2].volume *= .9
    elif change == "two_bodies":
        case[1].stockSolids.append(case[2])
    elif change == "unaligned_face":
        case[2].faces[0].geometry.normal = Vector(1/math.sqrt(2), 1/math.sqrt(2), 0)
    else:
        case[1].stockSolids = [NS(boundingBox=NS())]
    out = collect_face(case)
    assert out["raster"] is None and out["reason"] == "non_box_facing_stock"
    assert out["cut_depth_mm"] == pytest.approx(2)


@pytest.mark.parametrize("name,value,reason", [
    ("bottomHeight_mode", "from contour", "resolved_facing_heights_unavailable"),
    ("view_orientation_mode", "coordinateSystem", "non_setup_facing_orientation"),
    ("view_orientation_flipZ", True, "non_setup_facing_orientation"),
    ("passAngle", 45, "non_axis_aligned_facing_rectangle"),
    ("passExtension", -1, "non_axis_aligned_facing_rectangle"),
    ("stockOffset", -1, "non_axis_aligned_facing_rectangle"),
    ("stockXHigh", 0, "non_box_facing_stock"),
    ("doFinishingStep", True, "additional_facing_passes"),
    ("extendEndPasses", True, "additional_facing_passes"),
])
def test_unmodeled_facing_settings_do_not_claim_a_simple_raster(name, value, reason):
    case = facing_case(); case[0].parameters.values[name] = value
    out = collect_face(case)
    assert out.get("raster") is None and out["reason"] == reason


def test_custom_facing_boundary_is_not_replaced_by_whole_stock_bbox():
    case = facing_case(); case[0].parameters.values["stockContours"] = Contours([object()])
    assert collect_face(case)["reason"] == "custom_facing_boundary"


def test_axis_aligned_pass_angle_swaps_stroke_and_crossfeed_and_one_way_link_cost():
    case = facing_case(); case[0].parameters.values.update(passAngle=90, direction="climb")
    out = collect_face(case)
    assert out["stock_size_mm"] == pytest.approx([105, 170])
    assert out["raster"]["stroke_length_mm"] == pytest.approx(125.02)
    assert out["raster"]["crossfeed_span_mm"] == pytest.approx(170)
    assert out["raster"]["link_length_mm"] == pytest.approx(125.02)


def test_vertical_stock_is_removed_from_declared_facing_removal():
    case = facing_case(); case[0].parameters.values.update(useStockToLeave=True, verticalStockToLeave=.05)
    assert collect_face(case)["cut_depth_mm"] == pytest.approx(1.5)


def path_context(case):
    return selected_path_feed_context(*case[:3], SDK, classify_finishing_contours)


def test_selected_contact_path_proof_is_kinematics_without_stock_access_or_incoming_woc():
    case=contour_case()
    # Setup deliberately supplies only WCS; no stock body, mode or bounds exist.
    result=path_context(case)
    path=result["path_feed"]
    assert path["kind"]=="internal_circle" and path["validated"] is True
    assert path["contact_diameter_mm"]==pytest.approx(12.7127)
    assert path["incoming_engagement_inferred"] is False
    assert path["linear_load_approximation"] is True
    assert "declared profile" in path["load_assumption_note"]
    assert len(path["geometry_fingerprint"])==64
    assert set(result)=={"path_feed"}


def test_programmed_contact_offset_is_native_cm_and_changes_fingerprint_only_as_kinematics():
    case=contour_case();before=path_context(case)["path_feed"]
    case[0].parameters.values.update(useStockToLeave=True,stockToLeave=.025)
    after=path_context(case)["path_feed"]
    assert after["outgoing_radial_stock_mm"]==pytest.approx(.25)
    assert after["contact_diameter_mm"]==pytest.approx(12.2127)
    assert after["geometry_fingerprint"]!=before["geometry_fingerprint"]
    assert after["incoming_engagement_inferred"] is False


@pytest.mark.parametrize("changes",[
    {"compensationType":"in control"},{"surfaceSpeedOnArcs":True},
    {"doRoughingPasses":True},{"doMultipleFinishingPasses":True},
    {"wallTaperAngle":1},{"slopeAngle":1},
    {"view_orientation_mode":"useSelection"},{"view_orientation_flipZ":True},
    {"useStockToLeave":None},{"useStockToLeave":True,"stockToLeave":float("nan")},
    {"useStockToLeave":True,"stockToLeave":.4},
])
def test_unresolved_or_native_corrected_circle_retains_source_data(changes):
    case=contour_case();case[0].parameters.values.update(changes)
    result=path_context(case)
    assert "path_feed" not in result
    assert result["profile_model_unavailable_reason"]
    assert result["feed_reference_assumption"]


@pytest.mark.parametrize("change",["ambiguous_faces","missing_input","different_input","partial_ring","unknown_trim","open","reverted"])
def test_selected_path_never_uses_result_adjacency_or_invents_complete_circle(change):
    case=contour_case();chain,cylinder,plane=case[3:]
    if change=="ambiguous_faces":chain.inputGeometry[0].faces.append(plane)
    elif change=="missing_input":chain.inputGeometry=[]
    elif change=="different_input":chain.inputGeometry[0].geometry=Circle(center=Vector(1.1,2,3))
    elif change=="partial_ring":cylinder.edges[0].length/=2
    elif change=="unknown_trim":cylinder.edges.append(Edge(UnknownCurve(),length=1))
    elif change=="open":chain.isOpen=True
    elif change=="reverted":chain.isReverted=True
    result=path_context(case)
    assert "path_feed" not in result and result["profile_model_unavailable_reason"]


def test_selected_path_linear_perimeter_preserves_native_feed_with_visible_assumption():
    case=contour_case();case[3].value=[Edge(Line(),length=10)]
    result=path_context(case)
    assert "path_feed" not in result and "profile_model_unavailable_reason" not in result
    assert "Straight selected" in result["feed_reference_assumption"]


def test_selected_path_mixed_lines_and_circle_does_not_invent_fixed_multiplier():
    case=contour_case();case[3].value.append(Edge(Line(),length=10))
    result=path_context(case)
    assert "path_feed" not in result and result["profile_model_unavailable_reason"]


def test_selected_path_minimum_verified_contact_circle_controls_varying_holes():
    large=contour_case();small=contour_case()
    for edge in [small[3].value[0],small[3].inputGeometry[0],*small[4].edges]:
        edge.geometry.radius=.5;edge.length=2*math.pi*.5
    small[4].geometry.radius=.5
    large[0].parameters.values["contours"].chains.append(small[3])
    path=path_context(large)["path_feed"]
    assert path["contact_diameter_mm"]==10
    fingerprint=path["geometry_fingerprint"]
    small[4].edges[1].geometry.center.z+=.1
    assert path_context(large)["path_feed"]["geometry_fingerprint"]!=fingerprint


def test_selected_path_collection_never_mutates_native_selection():
    case=contour_case();chain=case[3]
    original=(chain.isOpen,chain.isReverted,list(chain.inputGeometry),list(chain.value))
    path_context(case)
    assert original==(chain.isOpen,chain.isReverted,list(chain.inputGeometry),list(chain.value))


@pytest.mark.parametrize("unit,diameter",[("unknown",6.35),("millimeters",True),("millimeters",None),("millimeters",float("inf"))])
def test_selected_path_refuses_unknown_tool_scale_or_invalid_diameter(unit,diameter):
    case=contour_case();case[2].update(unit=unit);case[2]["geometry"]["DC"]=diameter
    assert path_context(case)["profile_model_unavailable_reason"]


def test_selected_path_inch_cutter_is_scaled_before_internal_clearance_check():
    case=contour_case();case[2].update(unit="inches");case[2]["geometry"]["DC"]=.25
    assert path_context(case)["path_feed"]["contact_diameter_mm"]==pytest.approx(12.7127)
