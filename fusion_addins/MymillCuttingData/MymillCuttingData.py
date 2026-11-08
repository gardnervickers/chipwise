"""Docked operation cutting-data calculator; all Fusion calls stay on the UI thread."""
import hashlib, json, math, threading, traceback, sys, importlib.util
from pathlib import Path
import adsk.core, adsk.cam, adsk.fusion

PALETTE_ID="mymillCuttingData"
EVENT_ID="mymillCuttingDataResult"
COMMAND_ID="mymillShowCuttingData"
app=adsk.core.Application.get();ui=app.userInterface
bindings=[];palette=None;target=None;document=None;preview=None;busy=False;generation=0;custom_event=None;editor_open=False
dashboard_results={}
dashboard_catalog=None
generation_future=None
editor_transaction=None
root=Path(__file__).parent
if str(root) not in sys.path:sys.path.insert(0,str(root))
def load_contract(name,filename):
    spec=importlib.util.spec_from_file_location(name,root/filename)
    module=importlib.util.module_from_spec(spec);sys.modules[name]=module;spec.loader.exec_module(module)
    return module
operation_contract=load_contract("_mymill_operation_contract","operation_contract.py")
capability_contract=load_contract("_mymill_capability_contract","capabilities.py")
insert_metadata=load_contract("_mymill_insert_metadata","insert_metadata.py")
entry_contract=load_contract("_mymill_entry_context","entry_context.py")
path_feed_contract=load_contract("_mymill_path_feed_context","path_feed_context.py")
contour_direction_contract=load_contract("_mymill_contour_direction","contour_geometry.py")
finish_contract=load_contract("_mymill_finish_context","finish_context.py")
editor_contract=load_contract("_mymill_editor_transaction","editor_transaction.py")
operation_modes=load_contract("_mymill_operation_modes",root.resolve().parents[1]/"mymill_feeds/operation_modes.py")
tool_values_contract=load_contract("_mymill_tool_values",root.resolve().parents[1]/"mymill_feeds/tool_values.py")
tool_store=load_contract("_mymill_tool_store","tool_store.py")
intensity_store=load_contract("_mymill_intensity_store","intensity_store.py")
job_store=load_contract("_mymill_job_store","job_store.py")
job_check=load_contract("_mymill_job_check",root.resolve().parents[1]/"mymill_feeds/job_check.py")
calculator_client=load_contract("_mymill_calculator_client","calculator_client.py")
# Calculations run in one calculator process that stays running; see calculator_client.py.
calculator=calculator_client.Calculator()
STRATEGIES=operation_contract.STRATEGIES;operation_updates=operation_contract.operation_updates
apply_parameters=operation_contract.apply_parameters
discover=capability_contract.discover;baseline_updates=capability_contract.baseline_updates

def collection(c):return [c.item(i) for i in range(c.count)]

def operation_fingerprint(identity):
    # Applied receipts describe a result from this exact configured calculator.
    # A new frozen runtime invalidates the result while retaining user settings.
    runtime=json.loads((root/"runtime.json").read_text())
    return hashlib.sha256(json.dumps({**identity,"calculator_runtime":runtime},sort_keys=True).encode()).hexdigest()

def current_operation():
    global target,document,preview,generation,editor_open,generation_future,editor_transaction
    if document!=app.activeDocument:
        document=app.activeDocument;target=None;preview=None;generation+=1;editor_open=False;dashboard_results.clear();generation_future=None;editor_transaction=None
        machining_times.clear()
    selections=[s.entity for s in ui.activeSelections]
    ops=[e for e in selections if isinstance(e,adsk.cam.Operation)]
    if len(ops)==1 and not editor_open:target=ops[0]
    elif selections and not editor_open:target=None
    if target and not target.isValid:target=None;editor_transaction=None
    return target


def editor_identity(op):
    if op is None or not op.isValid or not op.tool:
        raise ValueError("Native editor operation is no longer valid")
    return (app.activeDocument,document_key(),op.operationId,json.loads(op.tool.toJson()).get("guid"))


def apply_cutting_result(operation,context,result,baseline_writer):
    """Track exact successful writer ownership while the native editor is open."""
    if not editor_open:
        return operation_contract.apply_cutting_result(operation,context,result,baseline_writer)
    if editor_transaction is None or not editor_transaction.matches(*editor_identity(operation)):
        raise ValueError("Native editor Cancel baseline is unavailable or changed; reopen the operation before applying")
    written=operation_contract.apply_cutting_result(operation,context,result,baseline_writer)
    editor_transaction.record_written(written)
    return written


def editor_failure(message):
    print(message)
    if palette and palette.isValid and palette.isVisible:send("error",{"error":message,"context_error":True})
    else:ui.messageBox(message)

def machine_limits(setup):
    machine=setup.machine
    if not machine:return {"name":"No machine assigned","limits":{},"notes":[]}
    limits={};notes=[]
    def walk(parts):
        for p in collection(parts):
            if p.spindle:
                sp=p.spindle
                limits.update(max_rpm=sp.maxSpeed,min_rpm=sp.minSpeed,spindle_power_kw=sp.power,peak_torque_rpm=sp.peakTorqueSpeed)
            walk(p.children)
    for e in collection(machine.elements):
        if isinstance(e,adsk.cam.KinematicsMachineElement):walk(e.parts)
        if isinstance(e,adsk.cam.ControllerConfigurationMachineElement):
            try:
                axes=[a.maxNormalSpeed*600 for a in collection(e.axisConfigurations) if isinstance(a,adsk.cam.LinearMachineAxisConfiguration) and a.maxNormalSpeed>0]
                if axes:limits["max_feed_mm_min"]=min(axes)
            except RuntimeError:notes.append("Fusion axis limits unavailable; using local profile")
    return {"name":machine.model,"limits":limits,"notes":notes}


def parameter_value(op,name):
    parameter=op.parameters.itemByName(name)
    return getattr(parameter.value,"value",None) if parameter else None


def finite_number(value):
    return float(value) if isinstance(value,(int,float)) and not isinstance(value,bool) and math.isfinite(value) else None


def scalar_parameter_schema(parameters):
    """Discover typed controls without evaluating CAD/stock selection values."""
    names=("FloatParameterValue","BooleanParameterValue","IntegerParameterValue",
           "StringParameterValue","ChoiceParameterValue")
    scalar_types=tuple(getattr(adsk.cam,name) for name in names if hasattr(adsk.cam,name))
    schema=[]
    for p in parameters:
        value=p.value
        if not scalar_types or not isinstance(value,scalar_types):continue
        raw=value.value
        if not isinstance(raw,(str,int,float,bool)):continue
        schema.append({"name":p.name,"title":p.title,"value":raw,"expression":p.expression,
                       "enabled":p.isEnabled,"editable":p.isEditable,"visible":p.isVisible,
                       "deprecated":p.isDeprecated,
                       "unit_type":int(value.type) if isinstance(value,adsk.cam.FloatParameterValue) else None})
    return schema


def native_depth_context(op,profile_controls):
    """Read programmed height limits, never reconstruct remaining stock.

    Per-selection contour/hole heights expose placeholder values on some Fusion
    strategies. Preserve their native fields but do not call their difference
    an evaluated cut depth. A declared profile remains usable without that bound.
    """
    doc=(profile_controls or {}).get("doc",{})
    if doc.get("role")!="command":return {}
    data={"depth_parameter":doc.get("parameter")}
    even=parameter_value(op,"useEvenStepdowns")
    if isinstance(even,bool):data["even_stepdowns"]=even
    top=finite_number(parameter_value(op,"topHeight_value"))
    bottom=finite_number(parameter_value(op,"bottomHeight_value"))
    top_mode=parameter_value(op,"topHeight_mode")
    bottom_mode=parameter_value(op,"bottomHeight_mode")
    data.update(top_height_mode=top_mode,bottom_height_mode=bottom_mode)
    if top is not None:data["programmed_top_mm"]=top*10
    if bottom is not None:data["programmed_bottom_mm"]=bottom*10
    per_selection={"from contour","from hole bottom","from hole top","to chamfer width"}
    if top_mode in per_selection or bottom_mode in per_selection:
        data["cut_depth_unavailable_reason"]="Depth is evaluated separately for each selected contour or hole."
    elif top is not None and bottom is not None and top>bottom:
        data.update(cut_depth_mm=(top-bottom)*10,cut_depth_basis="native_programmed_height_limits")
    return data


def native_cycle_depth_context(op):
    """Read an evaluated drilling span without pretending pecks are hole depth.

    Per-hole and chamfer targets are evaluated separately inside Fusion and
    commonly expose zero placeholders. Those cases need an explicit declared
    depth for depth/diameter derating; this function never walks hole geometry.
    """
    top=finite_number(parameter_value(op,"topHeight_value"))
    bottom=finite_number(parameter_value(op,"bottomHeight_value"))
    top_mode=parameter_value(op,"topHeight_mode")
    bottom_mode=parameter_value(op,"bottomHeight_mode")
    data={"hole_depth_status":"unavailable","top_height_mode":top_mode,"bottom_height_mode":bottom_mode}
    if top is not None:data["programmed_top_mm"]=top*10
    if bottom is not None:data["programmed_bottom_mm"]=bottom*10
    per_selection={"from contour","from hole bottom","from hole top","to chamfer width","from reference operation"}
    if top_mode in per_selection or bottom_mode in per_selection:
        data["hole_depth_unavailable_reason"]="Fusion evaluates depth separately for the selected holes; declare Hole depth to apply depth/diameter corrections."
    elif not isinstance(top_mode,str) or not top_mode or not isinstance(bottom_mode,str) or not bottom_mode:
        data["hole_depth_unavailable_reason"]="Native drilling height references are unavailable; declare Hole depth."
    elif top is None or bottom is None or top<=bottom:
        data["hole_depth_unavailable_reason"]="Native drilling limits do not establish a positive evaluated hole depth; declare Hole depth."
    elif parameter_value(op,"drillTipThroughBottom") is not False:
        data["hole_depth_unavailable_reason"]="Native drill-tip extension is not resolved by the height limits; declare total Hole depth."
    elif parameter_value(op,"cycleType") not in {"drilling","chip-breaking","deep-drilling"}:
        data["hole_depth_unavailable_reason"]="This cycle has additional depth semantics; declare total Hole depth."
    else:
        data.update(hole_depth_status="evaluated",hole_depth_mm=(top-bottom)*10,
                    hole_depth_basis="native_programmed_height_limits")
    return data


def profile_operation_request(op,ctx,settings):
    """Forward declared profile choices while retaining native context ownership."""
    strategy=getattr(op,"strategy",None) or ctx.get("operation",{}).get("strategy")
    if not strategy:raise ValueError("Native operation strategy is unavailable")
    return {**settings,"strategy":strategy,"tool":ctx["tool"],
            "machine_limits":ctx["machine"]["limits"],"operation_context":ctx["operation_context"],
            "capabilities":ctx["capabilities"],
            "tool_values":{**ctx["tool_values"],**(settings.get("tool_values") or {})}}


def bore_geometry(op,tool):
    """Selected diameter and programmed offset describe path kinematics only.

    Outgoing Stock to Leave changes the contact circle. It is not incoming WOC
    and never supplies the declared cutting profile's load assumption.
    """
    data={"compensation_type":parameter_value(op,"compensationType"),
          "finishing_passes":parameter_value(op,"doFinishingPasses"),
          "multiple_passes":parameter_value(op,"doMultiplePasses")}
    faces=parameter_value(op,"circularFaces") or []
    diameters=[];selected=[]
    for face in faces:
        cylinder=adsk.core.Cylinder.cast(face.geometry)
        diameter=finite_number(cylinder.radius*20) if cylinder else None
        if diameter is None or diameter<=0 or face.isParamReversed is not True:
            data["profile_model_unavailable_reason"]="Bore feed conversion requires selected internal cylindrical faces."
            return data
        origin=[finite_number(getattr(cylinder.origin,n,None)) for n in ("x","y","z")]
        axis=[finite_number(getattr(cylinder.axis,n,None)) for n in ("x","y","z")]
        if any(value is None for value in origin+axis) or math.hypot(*axis)<=0:
            data["profile_model_unavailable_reason"]="Selected bore cylinder geometry is unavailable; retain source data."
            return data
        diameters.append(diameter)
        selected.append({"diameter_mm":diameter,"inside":True,
                         "origin_mm":[value*10 for value in origin],"axis":axis})
    if not diameters:
        data["profile_model_unavailable_reason"]="Select internal cylindrical faces to establish the bore feed circle."
        return data
    data["hole_diameter_mm"]=min(diameters)
    use_stock=parameter_value(op,"useStockToLeave")
    offset=finite_number(parameter_value(op,"stockToLeave")) if use_stock is True else 0 if use_stock is False else None
    if offset is None:
        data["profile_model_unavailable_reason"]="Bore programmed radial offset is unavailable; retain source data."
        return data
    data.update(outgoing_radial_stock_mm=offset*10,contact_diameter_mm=min(diameters)-offset*20,
                contact_diameter_basis="selected_cylinder_minus_programmed_radial_offset")
    geometry=tool.get("geometry",{})
    diameter=finite_number(geometry.get("DC"))
    if diameter is not None and tool.get("unit")=="inches":diameter*=25.4
    if diameter is None or diameter<=0 or data["contact_diameter_mm"]<=diameter:
        data["profile_model_unavailable_reason"]="The programmed bore contact diameter must be wider than the cutter."
    elif data["compensation_type"]!="computer":
        data["profile_model_unavailable_reason"]="Modeled bore feed conversion requires computer compensation; retain source data."
    elif data["multiple_passes"] is not False or data["finishing_passes"] is not False:
        data["profile_model_unavailable_reason"]="Bore radial or finishing passes need per-pass kinematics; retain source data."
    if not data.get("profile_model_unavailable_reason"):
        identity={"selected_cylinders":selected,"outgoing_radial_stock_mm":offset*10,
                  "contact_diameter_mm":data["contact_diameter_mm"],"use_outgoing_offset":use_stock}
        data["path_feed"]={"kind":"internal_circle","validated":True,
            "contact_diameter_mm":data["contact_diameter_mm"],
            "contact_diameters_mm":sorted({diameter-offset*20 for diameter in diameters}),
            "selected_diameter_mm":data["hole_diameter_mm"],"outgoing_radial_stock_mm":offset*10,
            "geometry_fingerprint":hashlib.sha256(json.dumps(identity,sort_keys=True,separators=(",", ":")).encode()).hexdigest(),
            "source":"native_selected_bore_contact_circle",
            "basis":"selected_internal_cylinder_and_programmed_outgoing_offset",
            "input_reference":"contour","output_reference":"tool_center_xy",
            "linear_load_approximation":True,"incoming_engagement_inferred":False,
            "load_assumption_note":"Only feed-path kinematics are converted; cutting forces and engagement remain the declared profile's linear-cut approximation."}
    return data

def context(op=None):
    op=op or current_operation()
    if not op:return {"operation":None,"editing":False}
    cam=adsk.cam.CAM.cast(app.activeDocument.products.itemByProductType("CAMProductType"))
    setup=next(s for s in cam.setups if any(o.operationId==op.operationId for o in s.allOperations))
    if not op.tool:raise ValueError("Assign a tool to this operation first")
    tool=json.loads(op.tool.toJson());preset=op.toolPreset
    insert_data=insert_metadata.read(op.tool)
    facing_data=insert_metadata.read_facing(op.tool)
    tool_values=tool_store.read(op.tool,tool_values_contract)
    expressions={p.name:p.expression for p in op.parameters}
    parameters={}
    for n in ["maximumStepdown","optimalLoad","stepover","maximumStepover","threadPitch","tool_spindleSpeed","tool_feedCutting","tool_feedRamp","tool_feedPlunge","tool_feedPerRevolution"]:
        p=op.parameters.itemByName(n)
        if p:parameters[n]={"expression":p.expression,"mm":float(p.value.value)*10,"value":float(p.value.value)}
    schema=scalar_parameter_schema(op.parameters)
    st=next((s for s in setup.operations.compatibleStrategies if s.name==op.strategy),None)
    category={n:bool(getattr(st,n,False)) for n in ["isMillingStrategy","isTurningStrategy","isDrillingStrategy","isCuttingStrategy","isAdditiveStrategy","isFinishingStrategy","isRotaryStrategy"]}
    capabilities=discover(op.strategy,category,schema,tool)
    # A tool type with no load model in the palette tunes the operation's own feeds.
    modeled_tool=capability_contract.palette_family(tool) is not None
    capabilities["mode"]="model" if op.strategy in STRATEGIES and modeled_tool or capabilities.get("model_profile") else "baseline"
    # New profiles are selected by the headless worker. Legacy mode metadata
    # remains for older clients; it does not veto a compatible declared profile.
    capabilities["profile_scope"]={"mode":"model"}
    operation_context={"ramp":entry_contract.ramp_context(op.strategy,schema)}
    operation_context.update(native_depth_context(op,capabilities.get("profile_controls")))
    operation_context.update(finish_contract.native_finish_context(schema))
    if op.strategy=="contour2d":
        operation_context["roughing_passes"]=parameter_value(op,"doRoughingPasses")
        operation_context.update(path_feed_contract.selected_path_feed_context(
            op,setup,tool,adsk,contour_direction_contract.classify_finishing_contours))
    if capabilities.get("profile_controls",{}).get("woc",{}).get("parameter")=="optimalLoad":
        operation_context.update(adaptive_geometry(op))
    if op.strategy=="drill":
        operation_context["cycle_type"]=parameter_value(op,"cycleType")
        operation_context.update(native_cycle_depth_context(op))
    if op.strategy=="bore":
        operation_context.update(bore_geometry(op,tool))
    elif op.strategy=="circular":
        operation_context["profile_model_unavailable_reason"]="Circular milling needs validated contact-circle and helix controls; retain source data."
    tool_type=capability_contract.tool_types.normalized_type(tool.get("type"))
    tapping=op.strategy=="drill" and "tapping" in str(operation_context.get("cycle_type","")) and tool_type in capability_contract.tool_types.TAP_TYPES
    if op.strategy=="drill" and operation_context.get("cycle_type") not in {"drilling","chip-breaking","deep-drilling"}:capabilities["mode"]="model" if tapping else "baseline"
    if op.strategy=="thread":
        operation_context.update(thread_geometry(op))
        capabilities["mode"]="model" if tool_type==capability_contract.tool_types.THREAD_MILL and operation_context.get("major_diameter_mm") and operation_context.get("compensation_type")=="computer" else "baseline"
        if operation_context.get("compensation_type")!="computer":
            operation_context["profile_model_unavailable_reason"]="Modeled thread feed conversion requires computer compensation; retain source data."
        elif operation_context.get("major_diameter_estimated") or not operation_context.get("major_diameter_mm"):
            operation_context["profile_model_unavailable_reason"]="Thread major diameter is not established by native feature data; retain source data."
    if op.strategy=="bore" and (operation_context.get("multiple_passes") or operation_context.get("finishing_passes") or operation_context.get("compensation_type")!="computer"):capabilities["mode"]="baseline"
    if operation_context.get("profile_model_unavailable_reason"):
        capabilities["profile_scope"]={"mode":"source_data","reason":operation_context["profile_model_unavailable_reason"]}
        capabilities["mode"]="baseline"
    capabilities["calculation_modes"]=operation_modes.operation_mode_capabilities(op.strategy,capability_contract.tool_mode_family(tool) if capabilities["mode"]=="model" else "baseline")
    machine=machine_limits(setup)
    identity={"operation_id":op.operationId,"strategy":op.strategy,"tool":tool,"preset_id":preset.id if preset else None,"parameters":expressions,"machine":machine,"operation_context":operation_context,"capabilities":capabilities,"insert_metadata":insert_data,"facing_metadata":facing_data,"tool_values":tool_values}
    fingerprint=operation_fingerprint(identity)
    timing=machining_time(cam,op,expressions,fingerprint)
    return {"operation":{"id":op.operationId,"name":op.name,"strategy":op.strategy},"tool":tool,"preset_id":preset.id if preset else None,
            "insert_metadata":insert_data,"facing_metadata":facing_data,"tool_values":tool_values,"machine":machine,"parameters":parameters,"operation_context":operation_context,"capabilities":capabilities,"supported":capabilities["supported"],"fingerprint":fingerprint,"intensity":intensity_store.read(op),"saved_settings":job_store.read(op,"operation"),"machining_time":timing,"editing":bool(editor_open and target and target.operationId==op.operationId)}


def thread_geometry(op):
    """Selected thread side, programmed pitch and native feature major diameter."""
    def param(name):
        p=op.parameters.itemByName(name)
        return getattr(p.value,"value",None) if p else None
    data={"compensation_type":param("compensationType"),"multiple_passes":bool(param("doMultiplePasses"))}
    pitch=finite_number(param("threadPitch"))
    if pitch is not None and pitch>0:data["pitch_mm"]=pitch*10
    sides=set();diameters=[]
    faces=param("circularFaces") or []
    for face in faces:
        cylinder=adsk.core.Cylinder.cast(face.geometry)
        diameter=finite_number(cylinder.radius) if cylinder else None
        if diameter is None or diameter<=0:return data
        sides.add(bool(face.isParamReversed));diameters.append(diameter*20)
    if len(sides)!=1 or not diameters:return data
    internal=sides.pop();data["internal"]=internal
    data["selected_diameter_mm"]=min(diameters) if internal else max(diameters)
    major=finite_number(param("auto_threadMajorDiameter")) if param("auto_hasThreadData") is True else None
    if major is not None and major>0:
        data["major_diameter_mm"]=major*10
    return data


def adaptive_geometry(op):
    """Read native radial controls; profile WOC remains a declared assumption."""
    data={}
    for parameter,key in (("optimalLoad","nominal_load_mm"),("maximumLoad","maximum_load_mm"),
                          ("loadDeviation","load_deviation_mm")):
        value=finite_number(parameter_value(op,parameter))
        if value is not None and value>=0:data[key]=value*10
    nominal=data.get("nominal_load_mm")
    peak=data.get("maximum_load_mm")
    deviation=data.get("load_deviation_mm")
    if nominal is not None and nominal>0:
        if peak is not None and peak>=nominal:data["peak_to_nominal_ratio"]=peak/nominal
        if deviation is not None:data["load_deviation_ratio"]=deviation/nominal
    return data


machining_times={}
def machining_time(cam,op,expressions,model_fingerprint=None):
    """Cache by complete operation parameters and the current generation cohort."""
    if not op.hasToolpath:return None
    cohort=generation_status()
    key=(op.operationId,bool(op.isToolpathValid),hashlib.sha256(json.dumps(expressions,sort_keys=True).encode()).hexdigest(),
         model_fingerprint,id(generation_future),json.dumps(cohort,sort_keys=True))
    if key not in machining_times:
        try:
            t=cam.getMachiningTime(op,1.0,500.0,0.0)  # rapid 500 cm/min (5 m/min), no tool-change time
            machining_times[key]={"total_s":t.machiningTime,"feed_s":t.totalFeedTime,"rapid_s":t.totalRapidTime,"valid":bool(op.isToolpathValid)}
        except RuntimeError:
            machining_times[key]=None
        if len(machining_times)>500:machining_times.clear()
    return machining_times.get(key)


def document_key():
    doc=document or app.activeDocument
    if not doc:return None
    file=doc.dataFile
    # An unsaved document has no data file; its creation ID is stable and unique to it.
    return file.id if file else "session:"+doc.creationId


def active_cam():
    doc=app.activeDocument
    if not doc:return None
    try:return adsk.cam.CAM.cast(doc.products.itemByProductType("CAMProductType"))
    except RuntimeError:return None


def cam_operations():
    cam=active_cam()
    return [(setup,op) for setup in cam.setups for op in setup.allOperations if isinstance(op,adsk.cam.Operation)] if cam else []


def active_theme():
    try:
        value=int(app.preferences.generalPreferences.activeUserInterfaceTheme)
        return {0:"classic",1:"light",2:"dark",3:"dark-gray"}.get(value,"light")
    except (AttributeError,RuntimeError):return "light"


def workspace_snapshot():
    current_operation()
    groups={}
    cam=active_cam()
    for setup in cam.setups if cam else []:
        group={"id":str(setup.operationId),"name":setup.name,"saved_settings":job_store.read(setup,"setup"),"operations":[]}
        groups[str(setup.operationId)]=group
        for op in setup.allOperations:
            if not isinstance(op,adsk.cam.Operation):continue
            try:
                ctx=context(op);saved=dashboard_results.get(str(op.operationId))
                valid=bool(saved and saved["fingerprint"]==ctx["fingerprint"])
                ctx["can_apply"]=valid and (not editor_open or ctx["editing"])
                ctx["result"]=saved["payload"] if valid else None
                ctx["result_revision"]=saved.get("revision") if valid else None
            except Exception as error:
                ctx={"operation":{"id":op.operationId,"name":op.name,"strategy":op.strategy},"supported":False,"error":str(error),"can_apply":False}
            group["operations"].append(ctx)
    return {"catalog":dashboard_catalog,"theme":active_theme(),"document_id":document_key(),"document_name":app.activeDocument.name if app.activeDocument else "", "editing":editor_open,"setups":list(groups.values()),"busy":busy,"toolpath_generation":generation_status()}



def generation_status():
    if generation_future is None:return None
    try:return {"complete":generation_future.isGenerationCompleted,"total":generation_future.numberOfOperations,"completed":generation_future.numberOfCompleted}
    except Exception:return None


def regenerate_operations(operations):
    # Fusion owns dependency scope: skipValid=True regenerates every invalid path in the document,
    # including dependents invalidated by the applied operations.
    global generation_future
    if not operations:return
    cam=adsk.cam.CAM.cast(app.activeDocument.products.itemByProductType("CAMProductType"))
    generation_future=cam.generateAllToolpaths(True)

def start_dashboard_worker(data, action):
    config=json.loads((root/"runtime.json").read_text());epoch=generation;doc_key=document_key()
    def work():
        try:
            run=calculator.run(config,"mymill_feeds.workspace_cli",json.dumps(data),timeout=max(30,35*len(data.get("jobs",[]))))
            payload=json.loads(run.stdout) if run.stdout else {"ok":False,"error":run.stderr[-1000:] or "Calculator failed"}
        except Exception as error:payload={"ok":False,"error":str(error)}
        app.fireCustomEvent(EVENT_ID,json.dumps({"dashboard":True,"action":action,"generation":epoch,"document_id":doc_key,"payload":payload}))
    threading.Thread(target=work,daemon=True).start()

def send(action,data):
    if palette and palette.isValid:palette.sendInfoToHTML(action,json.dumps(data))

def update():
    try:
        send("workspace",workspace_snapshot())
    except Exception as e:send("error",{"error":str(e),"context_error":True})

class Selection(adsk.core.ActiveSelectionEventHandler):
    def notify(self,args):update()
class Starting(adsk.core.ApplicationCommandEventHandler):
    def notify(self,args):
        global preview,generation,editor_open,editor_transaction
        if args.commandId=="IronEditOperation":
            op=current_operation()
            if not editor_open:
                editor_transaction=None
                try:
                    if op:editor_transaction=editor_contract.EditorTransaction(*editor_identity(op),scalar_parameter_schema(op.parameters))
                except Exception as error:editor_failure("Could not capture native editor Cancel bindings: "+str(error))
            preview=None;generation+=1;editor_open=True
        update()
class Terminated(adsk.core.ApplicationCommandEventHandler):
    def notify(self,args):
        global target,preview,generation,editor_open,editor_transaction
        if args.commandId!="IronEditOperation":return
        failure=None
        try:
            reason=getattr(args,"terminationReason",None)
            cancelled=getattr(getattr(adsk.core,"CommandTerminationReason",None),"CancelledTerminationReason",None)
            if cancelled is not None and reason==cancelled and editor_transaction and editor_transaction.written:
                op=next((op for _,op in cam_operations() if str(op.operationId)==editor_transaction.operation_id),None)
                if not editor_transaction.matches(*editor_identity(op)):
                    raise ValueError("Document, operation or tool changed; Cancel bindings were not restored")
                editor_transaction.restore_cancelled(op.parameters)
        except Exception as error:failure="Chipwise could not restore native Cancel bindings: "+str(error)
        finally:
            target=None;preview=None;generation+=1;editor_open=False;editor_transaction=None;update()
        if failure:editor_failure(failure)
class DocumentChanged(adsk.core.DocumentEventHandler):
    def notify(self,args):
        global editor_transaction
        if editor_transaction and editor_transaction.document!=app.activeDocument:editor_transaction=None
        update()

class Result(adsk.core.CustomEventHandler):
    def notify(self,args):
        global busy,preview,dashboard_catalog
        result=json.loads(args.additionalInfo)
        if result.get("dashboard"):
            action=result["action"]
            if action in {"catalog","save_machine"}:
                if result["payload"].get("ok"):dashboard_catalog=result["payload"]["catalog"]
                send(action,result["payload"]);return
            busy=False
            if result["document_id"]!=document_key():
                send("batch_result",{"ok":False,"error":"Document or operation editor changed; calculate again."});return
            live={str(op.operationId):op for _,op in cam_operations()}
            payload=result["payload"]
            for row in payload.get("results",[]):
                op=live.get(str(row["id"]))
                try:valid=op is not None and context(op)["fingerprint"]==row["fingerprint"]
                except Exception:valid=False
                if not valid:row["payload"]={"ok":False,"error":"Tool or operation changed; calculate again."}
                if row["payload"].get("ok"):dashboard_results[str(row["id"])]=row
                else:dashboard_results.pop(str(row["id"]),None)
            send("batch_result",payload);send("workspace",workspace_snapshot());return
        busy=False
        if result["generation"]!=generation:send("error",{"error":"Operation changed; calculate again."});return
        now=context()
        if now.get("fingerprint")!=result["fingerprint"]:send("error",{"error":"Tool or operation changed; calculate again."});return
        if result["payload"].get("ok"):
            preview=result
            send("result",{**result["payload"],"editing":now.get("editing",False)})
        else:preview=None;send("error",result["payload"])

class Read(adsk.core.HTMLEventHandler):
    def notify(self,args):
        global busy,preview,generation
        try:
            data=json.loads(args.data or "{}")
            if args.action=="workspace":args.returnData=json.dumps(workspace_snapshot());return
            if args.action=="save_facing_limits":
                if busy:raise ValueError("Wait for calculation to finish")
                current_operation()
                if editor_open:raise ValueError("Facing limits will save after the toolpath editor closes")
                if data.get("document_id")!=document_key():raise ValueError("Document changed; reopen the operation")
                op=next((op for _,op in cam_operations() if str(op.operationId)==str(data["id"])),None)
                if op is None:raise ValueError("Operation no longer exists")
                tool=op.tool
                if json.loads(tool.toJson()).get("guid")!=data.get("tool_guid"):raise ValueError("Tool changed; reopen the operation")
                if op.strategy!="face" or json.loads(tool.toJson()).get("type")!="face mill":raise ValueError("Facing limits require an indexable face mill")
                cam=adsk.cam.CAM.cast(app.activeDocument.products.itemByProductType("CAMProductType"))
                with insert_metadata.preserve_cutting_parameters([op for _,op in cam_operations()]):
                    saved=insert_metadata.save_facing(tool,cam.documentToolLibrary,data["material"],data["limits"],data.get("expected"))
                fresh=next((t for t in collection(cam.documentToolLibrary) if json.loads(t.toJson()).get("guid")==data["tool_guid"]),None)
                if fresh is None or insert_metadata.read_facing(fresh).get(data["material"])!=saved:raise ValueError("Saved tool facing limits could not be read back")
                args.returnData=json.dumps({"limits":saved,"workspace":workspace_snapshot()});return
            if args.action=="save_insert":
                if busy:raise ValueError("Wait for calculation to finish")
                current_operation()
                if editor_open:raise ValueError("Finish the toolpath editor before saving shared tool information")
                if data.get("document_id")!=document_key():raise ValueError("Document changed; reopen insert information")
                live={str(op.operationId):op for _,op in cam_operations()}
                op=live.get(str(data["id"]))
                if op is None:raise ValueError("Operation no longer exists")
                if json.loads(op.tool.toJson()).get("guid")!=data.get("tool_guid"):raise ValueError("Tool changed; reopen insert information")
                cam=adsk.cam.CAM.cast(app.activeDocument.products.itemByProductType("CAMProductType"))
                with insert_metadata.preserve_cutting_parameters([op for _,op in cam_operations()]):
                    saved=insert_metadata.save(op.tool,cam.documentToolLibrary,data["metadata"],data.get("expected"))
                args.returnData=json.dumps({"metadata":saved,"workspace":workspace_snapshot()});return
            if args.action=="save_intensity":
                current_operation()
                if editor_open:raise ValueError("Intensity saves to the document after the toolpath editor closes")
                if data.get("document_id")!=document_key():raise ValueError("Document changed; reopen the palette")
                live={str(op.operationId):op for _,op in cam_operations()}
                for row in data.get("operations",[]):
                    op=live.get(str(row.get("id")))
                    if op is not None:intensity_store.write(op,row.get("value"))
                args.returnData=json.dumps({"workspace":workspace_snapshot()});return
            if args.action=="save_job_settings":
                current_operation()
                if editor_open:raise ValueError("Settings save to the document after the toolpath editor closes")
                if data.get("document_id")!=document_key():raise ValueError("Document changed; reopen the palette")
                cam=active_cam()
                live={str(op.operationId):op for _,op in cam_operations()}
                live_setups={str(setup.operationId):setup for setup in cam.setups} if cam else {}
                for kind,rows,entities in (("setup",data.get("setups",[]),live_setups),("operation",data.get("operations",[]),live)):
                    for row in rows:
                        entity=entities.get(str(row.get("id")))
                        if entity is not None:job_store.write(entity,kind,row.get("value"))
                args.returnData=json.dumps({"workspace":workspace_snapshot()});return
            if args.action=="check_job":args.returnData=json.dumps(check_job());return
            if args.action=="tool_libraries":
                op=next((op for _,op in cam_operations() if str(op.operationId)==str(data.get("id"))),None)
                if op is None or not op.tool:raise ValueError("Operation or tool no longer exists")
                args.returnData=json.dumps(tool_libraries_for(json.loads(op.tool.toJson())));return
            if args.action=="save_tool_values":
                if busy:raise ValueError("Wait for calculation to finish")
                current_operation()
                if editor_open:raise ValueError("Finish the toolpath editor before saving to the tool")
                if data.get("document_id")!=document_key():raise ValueError("Document changed; reopen the operation")
                op=next((op for _,op in cam_operations() if str(op.operationId)==str(data["id"])),None)
                if op is None:raise ValueError("Operation no longer exists")
                if json.loads(op.tool.toJson()).get("guid")!=data.get("tool_guid"):raise ValueError("Tool changed; reopen the operation")
                args.returnData=json.dumps(save_tool_values(op,data));return
            if args.action=="catalog":start_dashboard_worker({"action":"catalog"},"catalog");args.returnData=json.dumps({"started":True});return
            if args.action=="save_machine":
                if busy:raise ValueError("Wait for calculation to finish")
                start_dashboard_worker({"action":"save_machine","id":data["id"],"values":data["values"],"expected":data["expected"]},"save_machine");args.returnData=json.dumps({"started":True});return
            if args.action=="calculate_batch":
                if busy:raise ValueError("Calculation is already running")
                current_operation()
                if data.get("document_id")!=document_key():raise ValueError("Document changed; refresh the operations")
                live={str(op.operationId):op for _,op in cam_operations()};jobs=[];seen=set()
                for row in data.get("operations",[]):
                    key=str(row["id"])
                    if key in seen:raise ValueError("Duplicate operation")
                    seen.add(key);op=live.get(key)
                    if op is None:raise ValueError("Operation no longer exists")
                    ctx=context(op)
                    if not ctx["supported"]:raise ValueError("Operation has no editable cutting data")
                    request=profile_operation_request(op,ctx,row["settings"])
                    jobs.append({"id":key,"fingerprint":ctx["fingerprint"],"revision":row["revision"],"request":request})
                if not jobs:raise ValueError("Select at least one supported operation")
                start_dashboard_worker({"jobs":jobs},"calculate_batch");busy=True;args.returnData=json.dumps({"started":True});return
            if args.action=="apply_batch":
                current_operation()
                if data.get("document_id")!=document_key():raise ValueError("Document changed; refresh the operations")
                if busy:raise ValueError("Wait for calculation to finish")
                live={str(op.operationId):op for _,op in cam_operations()};rows=[];seen=set();applied=[]
                for selection in data.get("operations",[]):
                    key=str(selection["id"])
                    if key in seen:continue
                    seen.add(key)
                    try:
                        op=live.get(key)
                        if op is None:raise ValueError("Operation no longer exists")
                        ctx=context(op);saved=dashboard_results.get(key)
                        if editor_open and not ctx["editing"]:raise ValueError("Finish or cancel the open editor before applying to other operations")
                        if not saved or saved["fingerprint"]!=ctx["fingerprint"] or saved.get("revision")!=selection.get("revision"):raise ValueError("Tool, operation or settings changed; calculate again")
                        apply_cutting_result(op,ctx,saved["payload"],baseline_updates)
                        dashboard_results.pop(key,None);applied.append(op);rows.append({"id":key,"applied":True})
                    except Exception as error:rows.append({"id":key,"error":str(error)})
                generation_note=None
                if data.get("regenerate") and applied:
                    if editor_open:generation_note="Regenerate after closing the native operation editor."
                    else:
                        try:regenerate_operations(applied);generation_note="Regenerating invalid toolpaths in the document."
                        except Exception as error:generation_note="Values applied; toolpath generation failed: "+str(error)
                args.returnData=json.dumps({"results":rows,"workspace":workspace_snapshot(),"generation_note":generation_note});return
            if args.action=="read":args.returnData=json.dumps(context());return
            if args.action=="calculate":
                if busy:raise ValueError("Calculation is already running")
                ctx=context()
                if not ctx["operation"]:raise ValueError("Select an existing operation first")
                if not ctx.get("editing"):raise ValueError("Open the selected operation editor first")
                if not ctx.get("supported"):raise ValueError("This operation strategy is not supported yet")
                config=json.loads((root/"runtime.json").read_text())
                generation+=1;gen=generation;preview=None
                request=profile_operation_request(target,ctx,data)
                busy=True
                def work():
                    try:
                        run=calculator.run(config,"mymill_feeds.panel_cli",json.dumps(request),timeout=30)
                        payload=json.loads(run.stdout) if run.stdout else {"ok":False,"error":run.stderr[-1000:] or "Calculator failed"}
                    except Exception as e:payload={"ok":False,"error":str(e)}
                    app.fireCustomEvent(EVENT_ID,json.dumps({"payload":payload,"generation":gen,"fingerprint":ctx["fingerprint"]}))
                threading.Thread(target=work,daemon=True).start();args.returnData=json.dumps({"started":True});return
            if args.action=="apply":
                ctx=context()
                if not ctx.get("editing"):raise ValueError("Open the selected operation editor before applying")
                if not preview or preview["fingerprint"]!=ctx.get("fingerprint"):raise ValueError("Tool or operation changed; calculate again before applying")
                apply_cutting_result(target,ctx,preview["payload"],baseline_updates)
                preview=None;args.returnData=json.dumps({"applied":True,"operation_override":True,"context":context()});return

        except Exception as e:
            print(traceback.format_exc());args.returnData=json.dumps({"error":str(e) or type(e).__name__,"context_error":args.action=="read"})

def job_operations(cam):
    """What the pre-post check needs from every operation, tool numbers and diameters in mm."""
    rows=[]
    for setup in cam.setups:
        for op in setup.allOperations:
            if not isinstance(op,adsk.cam.Operation):continue
            row={"id":str(op.operationId),"name":op.name,"setup":setup.name,"strategy":op.strategy,
                 "suppressed":bool(getattr(op,"isSuppressed",False)),"has_toolpath":bool(op.hasToolpath),"toolpath_valid":bool(op.isToolpathValid)}
            cycle=op.parameters.itemByName("cycleType")
            row["cycle_type"]=getattr(cycle.value,"value",None) if cycle else None
            tool=op.tool
            if tool:
                record=json.loads(tool.toJson());post=record.get("post-process") or {};geometry=record.get("geometry") or {}
                factor=25.4 if record.get("unit")=="inches" else 1.0
                number=post.get("number");diameter=geometry.get("DC");body=geometry.get("LB")
                saved=tool_store.read(tool,tool_values_contract)
                row.update(tool_guid=record.get("guid"),tool_type=record.get("type"),tool_number=int(number) if isinstance(number,(int,float)) else None,
                           tool_diameter_mm=diameter*factor if isinstance(diameter,(int,float)) else None,tool_description=record.get("description") or "",
                           vendor=record.get("vendor") or "",product_id=record.get("product-id") or "",manual_tool_change=bool(post.get("manual-tool-change")),
                           stickout_mm=saved.get("stickout_mm") or (body*factor if isinstance(body,(int,float)) else None))
            rows.append(row)
    return rows

def rigid_tapping_programs(cam):
    """NC programs that post tapping as rigid tapping, [] if none, None if no program says."""
    try:programs=[cam.ncPrograms.item(i) for i in range(cam.ncPrograms.count)]
    except Exception:return None
    names=[];known=False
    for program in programs:
        try:parameter=program.postParameters.itemByName("useRigidTapping")
        except Exception:parameter=None
        if parameter is None:continue
        known=True
        if bool(getattr(parameter.value,"value",False)):names.append(program.name)
    return names if known else None

def check_job():
    cam=active_cam()
    if not cam:raise ValueError("Open a Manufacture document first")
    table=None
    try:
        config=json.loads((root/"runtime.json").read_text())
        table=job_check.parse_tool_table((Path(config.get("config_root",config["repo"]))/"tool.tbl").read_text(encoding="utf-8"))
    except Exception:print(traceback.format_exc())
    return {"document_id":document_key(),**job_check.check_job(job_operations(cam),table,rigid_tapping_programs(cam))}

library_cache={"entries":None,"sources":{}}
def tool_libraries():return adsk.cam.CAMManager.get().libraryManager.toolLibraries

def tool_libraries_for(record):
    """Writable libraries for the picker, and the library this tool came from when it can be found."""
    libraries=tool_libraries()
    if library_cache["entries"] is None:library_cache["entries"]=tool_store.list_libraries(libraries,adsk.cam.LibraryLocations)
    guid=record.get("guid")
    if guid not in library_cache["sources"]:
        library_cache["sources"][guid]=tool_store.source_library(libraries,library_cache["entries"],record,adsk.core.URL.create)
    return {"libraries":library_cache["entries"],"source_url":library_cache["sources"][guid]}

def save_tool_values(op,data):
    """Save to the document tool first (shared by every operation using it), then upsert into the chosen library."""
    cam=adsk.cam.CAM.cast(app.activeDocument.products.itemByProductType("CAMProductType"))
    tool=op.tool;guid=data["tool_guid"]
    with insert_metadata.preserve_cutting_parameters([o for _,o in cam_operations()]):
        saved=tool_store.save_document(tool,cam.documentToolLibrary,tool_values_contract,data["values"],data.get("expected"))
    fresh=next((t for t in collection(cam.documentToolLibrary) if json.loads(t.toJson()).get("guid")==guid),None)
    if fresh is None or tool_store.read(fresh,tool_values_contract)!=saved:raise ValueError("Saved tool values could not be read back")
    library=None;url=data.get("library_url")
    if url:
        name=next((e["name"] for e in library_cache["entries"] or [] if e["url"]==url),url)
        try:
            with insert_metadata.preserve_cutting_parameters([o for _,o in cam_operations()]):
                outcome=tool_store.upsert(tool_libraries(),url,fresh,tool_values_contract,saved,adsk.cam.Tool.createFromJson,adsk.core.URL.create)
            library={"ok":True,"url":url,"name":name,**outcome}
            library_cache["sources"][guid]=url
        except Exception as error:
            print(traceback.format_exc());library={"ok":False,"url":url,"name":name,"error":str(error) or type(error).__name__}
    return {"values":saved,"library":library,"workspace":workspace_snapshot()}

class OpenPanel(adsk.core.CommandCreatedEventHandler):
    def notify(self,args):show_panel()

def bind(event,handler):event.add(handler);bindings.append((event,handler))
def show_panel():
    global palette
    if palette and palette.isValid:palette.isVisible=True;update();return
    # A palette left behind by an earlier instance of this add-in (for example a
    # restart whose stop() ran in another module copy) blocks add(); replace it.
    stale=ui.palettes.itemById(PALETTE_ID)
    if stale and stale.isValid:stale.deleteMe()
    # The panel asks for the workspace as soon as it loads, and a request sent before
    # incomingFromHTML has a handler never resolves; so listen first, then load the panel.
    # add() needs a local file (it rejects about:blank); blank.html has no scripts.
    palette=ui.palettes.add(PALETTE_ID,"Chipwise",(root/"blank.html").as_uri(),False,True,True,470,850,True)
    reader=Read()
    try:
        bind(palette.incomingFromHTML,reader)
        palette.htmlFileURL=(root/"panel.html").as_uri()+"?v="+str((root/"panel.html").stat().st_mtime_ns)
    except BaseException:
        # A palette stuck on blank.html would be reused by every reopen; drop it and its
        # handler so the next open starts over, and report the original failure.
        failed,palette=palette,None
        for event,h in [entry for entry in bindings if entry[1] is reader]:
            bindings.remove((event,h))
            try:event.remove(h)
            except Exception:pass
        try:failed.deleteMe()
        except Exception:pass
        raise
    palette.isVisible=True
    try:palette.dockingState=adsk.core.PaletteDockingStates.PaletteDockStateRight
    except RuntimeError as error:print(f"Chipwise: could not dock the panel; keeping it floating ({error})")

def run(context_arg):
    global custom_event
    custom_event=app.registerCustomEvent(EVENT_ID);bind(custom_event,Result())
    for event,h in [(ui.activeSelectionChanged,Selection()),(ui.commandStarting,Starting()),(ui.commandTerminated,Terminated()),(app.documentActivated,DocumentChanged())]:bind(event,h)
    definition=ui.commandDefinitions.itemById(COMMAND_ID) or ui.commandDefinitions.addButtonDefinition(COMMAND_ID,"Chipwise","Calculate and apply cutting data for CAM operations")
    bind(definition.commandCreated,OpenPanel())
    toolbar=ui.allToolbarPanels.itemById("CAMManagePanel")
    if toolbar and not toolbar.controls.itemById(COMMAND_ID):toolbar.controls.addCommand(definition)
    show_panel()
    threading.Thread(target=warm_calculator,daemon=True).start()

def warm_calculator():
    # Start the calculator process now, so the first calculation does not wait for Python to start.
    try:calculator.warm(json.loads((root/"runtime.json").read_text()))
    except Exception:pass

def stop(context_arg=None):
    global generation,busy,preview,target,editor_open,editor_transaction
    generation+=1;busy=False;preview=None;target=None;editor_open=False;editor_transaction=None;dashboard_results.clear()
    calculator.stop()
    for event,h in bindings:
        try:event.remove(h)
        except:pass
    bindings.clear()
    if palette and palette.isValid:palette.deleteMe()
    try:app.unregisterCustomEvent(EVENT_ID)
    except:pass
    toolbar=ui.allToolbarPanels.itemById("CAMManagePanel")
    if toolbar and toolbar.controls.itemById(COMMAND_ID):toolbar.controls.itemById(COMMAND_ID).deleteMe()
    definition=ui.commandDefinitions.itemById(COMMAND_ID)
    if definition:definition.deleteMe()
