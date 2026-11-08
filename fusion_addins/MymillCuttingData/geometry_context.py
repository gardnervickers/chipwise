"""Collect bounded native geometry evidence; all SDK calls stay in the adapter."""
import math


def scalar(op,name):
    p=op.parameters.itemByName(name)
    return getattr(p.value,"value",None) if p else None


def _point(point):return [point.x*10,point.y*10,point.z*10]
def _vector(vector):return [vector.x,vector.y,vector.z]
def _dot(a,b):return sum(x*y for x,y in zip(a,b))


def _rectangular_stock(setup,op,sdk):
    modes=sdk.cam.SetupStockModes
    if setup.stockMode in (modes.RelativeBoxStock,modes.FixedBoxStock):return True
    if setup.stockMode!=modes.SolidStock:return False
    bodies=[]
    for entity in setup.stockSolids:
        body=sdk.fusion.BRepBody.cast(entity)
        if body:bodies.append(body)
        elif sdk.fusion.Occurrence.cast(entity):bodies.extend(entity.bRepBodies)
        else:return False
    if len(bodies)!=1 or bodies[0].faces.count!=6:return False
    matrix=setup.workCoordinateSystem.asArray()
    axes=[[matrix[i],matrix[i+4],matrix[i+8]] for i in range(3)]
    counts=[0,0,0];positions=[[],[],[]]
    for face in bodies[0].faces:
        plane=sdk.core.Plane.cast(face.geometry)
        if not plane:return False
        aligned=[i for i,a in enumerate(axes) if abs(abs(_dot(_vector(plane.normal),a))-1)<1e-8]
        if len(aligned)!=1:return False
        counts[aligned[0]]+=1
        positions[aligned[0]].append(_dot(_point(plane.origin),axes[aligned[0]]))
    if counts!=[2,2,2]:return False
    spans=[]
    for axis in "XYZ":
        lo,hi=scalar(op,"stock"+axis+"Low"),scalar(op,"stock"+axis+"High")
        if not all(isinstance(v,(int,float)) and math.isfinite(v) for v in (lo,hi)) or hi<=lo:return False
        spans.append((hi-lo)*10)
    volume=spans[0]*spans[1]*spans[2]
    if any(abs(abs(p[1]-p[0])-span)>max(1e-5,span*1e-7) for p,span in zip(positions,spans)):
        return False
    return abs(bodies[0].volume*1000-volume)<=max(1e-5,volume*1e-7)


def collect_contour_geometry(op,setup,tool,sdk,classify):
    """Use first-input adjacency for placement, result edges for the contour.

    A raw BRep edge's parameter direction does not encode Fusion's automatic
    chain placement. The narrow supported witness is an unreverted circle at
    the bottom of a unique higher cylinder, adjacent to its boundary plane.
    The classifier checks all geometry; unsupported orientations stay unresolved.
    """
    if scalar(op,"surfaceSpeedOnArcs") is True:
        return {"status":"unsupported","reason":"circular_feed_already_owned_by_cam"}
    if scalar(op,"doMultipleFinishingPasses") is True:
        return {"status":"unsupported","reason":"multiple_radial_finishing_passes_need_separate_geometry"}
    if any(scalar(op,n) not in (None,0) for n in ("wallTaperAngle","slopeAngle")):
        return {"status":"unsupported","reason":"varying_radius_contour_needs_separate_geometry"}
    mode=scalar(op,"view_orientation_mode")
    matrix=setup.workCoordinateSystem.asArray()
    axis=[matrix[2],matrix[6],matrix[10]]
    if mode!="useWCS" or scalar(op,"view_orientation_flipZ") is not False:
        axis=None
    values=op.parameters.itemByName("contours").value.getCurveSelections()
    selections=[]
    for index in range(values.count):
        chain=values.item(index)
        selection={"type":chain.objectType,"open":getattr(chain,"isOpen",None),
                   "reverted":getattr(chain,"isReverted",None),"edges":[],
                   "placement_policy":"automatic_higher_cylinder"}
        inputs=list(chain.inputGeometry)
        initial=sdk.fusion.BRepEdge.cast(inputs[0]) if inputs else None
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
                for face in initial.faces if initial else []:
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
                                if (abs(abs(_dot(normal,axis))-1)<1e-8
                                        and abs(end.radius-circle.radius)<1e-7 and coaxial
                                        and abs(boundary.length-2*math.pi*end.radius)<1e-7):
                                    ends.append(axial)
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
                    else:
                        evidence["faces"].append({"surface":face.geometry.objectType})
            selection["edges"].append(evidence)
        selections.append(selection)
    scale=25.4 if tool.get("unit")=="inches" else 1
    result=classify(selections,strategy=op.strategy,roughing_passes=scalar(op,"doRoughingPasses"),
        compensation_type=scalar(op,"compensationType"),cutter_diameter_mm=tool.get("geometry",{}).get("DC",0)*scale,
        cutter_family=tool.get("type"),tool_axis=axis)
    if result.get("status")=="circular":
        stock=scalar(op,"stockToLeave") if scalar(op,"useStockToLeave") else 0
        if not isinstance(stock,(int,float)) or isinstance(stock,bool) or not math.isfinite(stock):
            return {"status":"unresolved","reason":"outgoing_radial_stock_unavailable"}
        result["outgoing_radial_stock_mm"]=stock*10
        result["contact_diameter_mm"]=result["controlling_diameter_mm"]-stock*20
    return result


def collect_facing_geometry(op,setup,sdk):
    """Declare a simple stock-box raster estimate, never measured cut engagement."""
    top,bottom=scalar(op,"topHeight_value"),scalar(op,"bottomHeight_value")
    if (not all(isinstance(x,(int,float)) and not isinstance(x,bool) and math.isfinite(x) for x in (top,bottom))
            or scalar(op,"bottomHeight_mode") in {"from contour","from hole bottom","from hole top"}):
        return {"reason":"resolved_facing_heights_unavailable"}
    stock=scalar(op,"verticalStockToLeave") if scalar(op,"useStockToLeave") else 0
    if not isinstance(stock,(int,float)) or not math.isfinite(stock):
        return {"reason":"facing_axial_stock_unavailable"}
    depth=(top-bottom-stock)*10
    if depth<=0:return {"reason":"no_positive_facing_removal"}
    out={"cut_depth_mm":depth,"source":"native_facing_heights","raster":None,
         "entry_engagement_verified":False}
    if scalar(op,"view_orientation_mode")!="useWCS" or scalar(op,"view_orientation_flipZ") is not False:
        return {**out,"reason":"non_setup_facing_orientation"}
    if not _rectangular_stock(setup,op,sdk):return {**out,"reason":"non_box_facing_stock"}
    contours=op.parameters.itemByName("stockContours")
    if contours and contours.value.getCurveSelections().count:
        return {**out,"reason":"custom_facing_boundary"}
    names=("stockXLow","stockXHigh","stockYLow","stockYHigh","passAngle","passExtension","stockOffset")
    values=[scalar(op,n) for n in names]
    if not all(isinstance(x,(int,float)) and not isinstance(x,bool) and math.isfinite(x) for x in values):
        return {**out,"reason":"facing_rectangle_unavailable"}
    xl,xh,yl,yh,angle,extension,offset=values
    if xh<=xl or yh<=yl or extension<0 or offset<0 or abs(angle/90-round(angle/90))>1e-8:
        return {**out,"reason":"non_axis_aligned_facing_rectangle"}
    if scalar(op,"doFinishingStep") or scalar(op,"extendEndPasses"):
        return {**out,"reason":"additional_facing_passes"}
    length,width=(xh-xl)*10+offset*20,(yh-yl)*10+offset*20
    if round(angle/90)%2:length,width=width,length
    stroke=length+extension*20
    # Full width is a conservative declaration of centerline span including
    # the first partial stripe. It is not a cutter-wide first-stripe assumption.
    out.update(raster={"stroke_length_mm":stroke,"crossfeed_span_mm":width,
                       "link_length_mm":0 if scalar(op,"direction")=="both ways" else stroke},
               source="native_box_facing_raster_estimate",reason=None,
               stock_size_mm=[length,width],pass_angle_deg=angle,
               span_basis="full_stock_width_with_partial_entry_stripe")
    return out
