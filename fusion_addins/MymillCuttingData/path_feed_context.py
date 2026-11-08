"""Selected programmed-path kinematics, independent of declared cutting loads.

This reads only selected contour geometry and explicit CAM path controls. It
does not inspect stock bodies, reconstruct remaining material, infer incoming
radial engagement, or change any selection. The supplied pure classifier proves
the narrow complete-circle placement case; other circular cases retain source
data rather than receiving an unconverted peripheral model feed.
"""
import hashlib
import json
import math


def _scalar(op,name):
    parameter=op.parameters.itemByName(name)
    return getattr(parameter.value,"value",None) if parameter else None


def _point(point):return [point.x*10,point.y*10,point.z*10]
def _vector(vector):return [vector.x,vector.y,vector.z]
def _dot(a,b):return sum(x*y for x,y in zip(a,b))


def _unavailable(reason, *, source_data=True):
    out={"path_feed_unavailable_reason":reason,
         "feed_reference_assumption":"No automatic circular conversion is established for this programmed path."}
    if source_data:out["profile_model_unavailable_reason"]=reason+" Retain source data."
    return out


def _selections(op,setup,sdk):
    matrix=setup.workCoordinateSystem.asArray()
    axis=[matrix[2],matrix[6],matrix[10]]
    if (_scalar(op,"view_orientation_mode")!="useWCS"
            or _scalar(op,"view_orientation_flipZ") is not False):axis=None
    parameter=op.parameters.itemByName("contours")
    if not parameter:return [],axis
    curves=parameter.value.getCurveSelections();selections=[]
    for index in range(curves.count):
        chain=curves.item(index)
        selection={"type":chain.objectType,"open":getattr(chain,"isOpen",None),
                   "reverted":getattr(chain,"isReverted",None),"edges":[],
                   "placement_policy":"automatic_higher_cylinder"}
        inputs=list(chain.inputGeometry)
        initial=sdk.fusion.BRepEdge.cast(inputs[0]) if inputs else None
        initial_circle=sdk.core.Circle3D.cast(initial.geometry) if initial else None
        for entity in chain.value:
            edge=sdk.fusion.BRepEdge.cast(entity)
            if not edge:
                selection["edges"].append({"curve_type":entity.objectType});continue
            circle=sdk.core.Circle3D.cast(edge.geometry)
            evidence={"curve_type":edge.geometry.objectType,"edge_param_reversed":edge.isParamReversed,
                      "length_mm":edge.length*10,"faces":[]}
            if circle:
                center=_point(circle.center)
                evidence.update(radius_mm=circle.radius*10,center_mm=center,normal=_vector(circle.normal))
                # Fusion's initial chain placement is determined by this first
                # input edge's adjacent faces, not by the raw result-edge winding.
                matched_initial=(initial_circle is not None
                    and abs(initial_circle.radius-circle.radius)<1e-7
                    and math.dist(_point(initial_circle.center),center)<1e-6
                    and abs(abs(_dot(_vector(initial_circle.normal),_vector(circle.normal)))-1)<1e-8
                    and abs(initial.length-2*math.pi*circle.radius)<1e-7)
                for face in initial.faces if matched_initial else []:
                    cylinder=sdk.core.Cylinder.cast(face.geometry)
                    plane=sdk.core.Plane.cast(face.geometry)
                    if cylinder:
                        face_data={"surface":"cylinder","radius_mm":cylinder.radius*10,
                                   "origin_mm":_point(cylinder.origin),"axis":_vector(cylinder.axis),
                                   "inside":face.isParamReversed}
                        ends=[];complete=True
                        for boundary in face.edges:
                            end=sdk.core.Circle3D.cast(boundary.geometry)
                            if end and axis:
                                normal=_vector(end.normal)
                                delta=[p-c for p,c in zip(_point(end.center),center)]
                                axial=_dot(delta,axis)
                                coaxial=math.hypot(*[d-axial*a for d,a in zip(delta,axis)])<1e-6
                                if (abs(abs(_dot(normal,axis))-1)<1e-8 and coaxial
                                        and abs(end.radius-circle.radius)<1e-7
                                        and abs(boundary.length-2*math.pi*end.radius)<1e-7):ends.append(axial)
                                else:complete=False
                            else:
                                seam=sdk.core.Line3D.cast(boundary.geometry)
                                if not seam or not axis or abs(abs(_dot(_vector(seam.direction),axis))-1)>1e-8:
                                    complete=False
                        if complete and len(ends)==2:
                            face_data.update(axial_interval_from_circle_mm=[min(ends),max(ends)],
                                             axial_interval_basis="trimmed_circular_boundaries")
                        evidence["faces"].append(face_data)
                    elif plane:
                        evidence["faces"].append({"surface":"plane","origin_mm":_point(plane.origin),
                                                  "normal":_vector(plane.normal)})
                    else:evidence["faces"].append({"surface":face.geometry.objectType})
            selection["edges"].append(evidence)
        selections.append(selection)
    return selections,axis


def selected_path_feed_context(op,setup,tool,sdk,classify):
    """Return a verified internal contact circle or an explicit feed assumption."""
    try:selections,axis=_selections(op,setup,sdk)
    except (AttributeError,TypeError,ValueError,RuntimeError):
        return _unavailable("Selected path evidence is unavailable from native geometry.")
    edges=[edge for selection in selections for edge in selection["edges"]]
    if edges and all(edge["curve_type"]=="adsk::core::Line3D" for edge in edges):
        return {"feed_reference_assumption":"Straight selected segments use tool-center feed; no circular conversion is needed."}
    if _scalar(op,"surfaceSpeedOnArcs") is True:
        return _unavailable("Fusion already owns circular feed correction for this operation.")
    if _scalar(op,"doMultipleFinishingPasses") is True or _scalar(op,"doRoughingPasses") is True:
        return _unavailable("Multiple radial contour paths need separate contact-circle kinematics.")
    if any(_scalar(op,name) not in (None,0) for name in ("wallTaperAngle","slopeAngle")):
        return _unavailable("Varying-radius contour paths need separate circular-feed kinematics.")
    unit=tool.get("unit")
    diameter=tool.get("geometry",{}).get("DC")
    if (unit not in {"millimeters","inches"} or isinstance(diameter,bool)
            or not isinstance(diameter,(int,float)) or not math.isfinite(diameter) or diameter<=0):
        return _unavailable("A finite cutter diameter and explicit tool units are required for circular feed conversion.")
    cutter=diameter*(25.4 if unit=="inches" else 1)
    geometry=classify(selections,strategy=op.strategy,roughing_passes=_scalar(op,"doRoughingPasses"),
        compensation_type=_scalar(op,"compensationType"),cutter_diameter_mm=cutter,
        cutter_family=tool.get("type"),tool_axis=axis)
    if geometry.get("status")!="circular":
        return _unavailable("Selected circular path placement is unresolved: "+str(geometry.get("reason") or "no complete circle"))
    if geometry.get("side")!="internal":
        return {"feed_reference_assumption":"Verified external circles retain the unconverted tool-center feed; circular speed-up is not assumed.",
                "path_feed_unavailable_reason":"External circular conversion is not selected."}
    use_offset=_scalar(op,"useStockToLeave")
    offset=_scalar(op,"stockToLeave") if use_offset is True else 0 if use_offset is False else None
    if isinstance(offset,bool) or not isinstance(offset,(int,float)) or not math.isfinite(offset):
        return _unavailable("The programmed outgoing wall offset is unavailable for the contact circle.")
    contact=geometry["controlling_diameter_mm"]-offset*20
    if not math.isfinite(contact) or contact<=cutter:
        return _unavailable("The programmed internal contact circle must be wider than the cutter.")
    identity={"selected_geometry":geometry["fingerprint"],"contact_diameter_mm":contact,
              "outgoing_radial_stock_mm":offset*10,"use_outgoing_offset":use_offset}
    fingerprint=hashlib.sha256(json.dumps(identity,sort_keys=True,separators=(",", ":")).encode()).hexdigest()
    return {"path_feed":{
        "kind":"internal_circle","validated":True,"contact_diameter_mm":contact,
        "selected_diameter_mm":geometry["controlling_diameter_mm"],
        "outgoing_radial_stock_mm":offset*10,"geometry_fingerprint":fingerprint,
        "source":"native_selected_programmed_contact_circle",
        "basis":"complete_internal_circle_and_programmed_outgoing_offset",
        "input_reference":"contour","output_reference":"tool_center_xy",
        "linear_load_approximation":True,
        "load_assumption_note":"Only feed-path kinematics are converted; cutting forces and engagement remain the declared profile's linear-cut approximation.",
        "incoming_engagement_inferred":False,
    }}
