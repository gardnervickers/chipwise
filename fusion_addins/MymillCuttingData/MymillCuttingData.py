"""Docked operation cutting-data calculator; all Fusion calls stay on the UI thread."""
import hashlib, json, os, subprocess, threading, traceback, sys, importlib.util
from pathlib import Path
import adsk.core, adsk.cam, adsk.fusion

PALETTE_ID="mymillCuttingData"
EVENT_ID="mymillCuttingDataResult"
COMMAND_ID="mymillShowCuttingData"
app=adsk.core.Application.get();ui=app.userInterface
bindings=[];palette=None;target=None;document=None;preview=None;busy=False;generation=0;custom_event=None;editor_open=False
root=Path(__file__).parent
if str(root) not in sys.path:sys.path.insert(0,str(root))
def load_contract(name,filename):
    spec=importlib.util.spec_from_file_location(name,root/filename)
    module=importlib.util.module_from_spec(spec);sys.modules[name]=module;spec.loader.exec_module(module)
    return module
operation_contract=load_contract("_mymill_operation_contract","operation_contract.py")
capability_contract=load_contract("_mymill_capability_contract","capabilities.py")
STRATEGIES=operation_contract.STRATEGIES;operation_updates=operation_contract.operation_updates
discover=capability_contract.discover;baseline_updates=capability_contract.baseline_updates

def collection(c):return [c.item(i) for i in range(c.count)]

def current_operation():
    global target,document,preview,generation,editor_open
    if document!=app.activeDocument:
        document=app.activeDocument;target=None;preview=None;generation+=1;editor_open=False
    selections=[s.entity for s in ui.activeSelections]
    ops=[e for e in selections if isinstance(e,adsk.cam.Operation)]
    if len(ops)==1 and not editor_open:target=ops[0]
    elif selections and not editor_open:target=None
    if target and not target.isValid:target=None
    return target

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

def context():
    op=current_operation()
    if not op:return {"operation":None,"editing":False}
    cam=adsk.cam.CAM.cast(app.activeDocument.products.itemByProductType("CAMProductType"))
    setup=next(s for s in cam.setups if any(o.operationId==op.operationId for o in s.allOperations))
    if not op.tool:raise ValueError("Assign a tool to this operation first")
    tool=json.loads(op.tool.toJson());preset=op.toolPreset
    expressions={p.name:p.expression for p in op.parameters}
    parameters={}
    for n in ["maximumStepdown","optimalLoad","stepover","maximumStepover","threadPitch","tool_spindleSpeed","tool_feedCutting","tool_feedPlunge","tool_feedPerRevolution"]:
        p=op.parameters.itemByName(n)
        if p:parameters[n]={"expression":p.expression,"mm":float(p.value.value)*10,"value":float(p.value.value)}
    schema=[]
    for p in op.parameters:
        v=p.value;raw=getattr(v,"value",None)
        if not isinstance(raw,(str,int,float,bool)):continue
        schema.append({"name":p.name,"title":p.title,"value":raw,"expression":p.expression,"enabled":p.isEnabled,"editable":p.isEditable,"visible":p.isVisible,"deprecated":p.isDeprecated,"unit_type":int(v.type) if isinstance(v,adsk.cam.FloatParameterValue) else None})
    st=next((s for s in setup.operations.compatibleStrategies if s.name==op.strategy),None)
    category={n:bool(getattr(st,n,False)) for n in ["isMillingStrategy","isTurningStrategy","isDrillingStrategy","isCuttingStrategy","isAdditiveStrategy","isFinishingStrategy","isRotaryStrategy"]}
    capabilities=discover(op.strategy,category,schema,tool)
    simple_tool=tool.get("type","").lower() in {"flat end mill","bull nose end mill","face mill","drill","spot drill"}
    capabilities["mode"]="model" if op.strategy in STRATEGIES and simple_tool or capabilities.get("model_profile") else "baseline"
    operation_context={}
    if op.strategy=="contour2d":
        operation_context["roughing_passes"]=bool(op.parameters.itemByName("doRoughingPasses").value.value)
    if op.strategy=="drill":
        operation_context["cycle_type"]=op.parameters.itemByName("cycleType").value.value
    if op.strategy=="bore":
        faces=op.parameters.itemByName("circularFaces").value.value
        diameters=[]
        for face in faces:
            cylinder=adsk.core.Cylinder.cast(face.geometry)
            if not cylinder or not face.isParamReversed:
                capabilities["mode"]="baseline";continue
            diameters.append(cylinder.radius*20)
        if not diameters:capabilities["mode"]="baseline"
        operation_context["hole_diameter_mm"]=min(diameters) if diameters else 0
        operation_context["radial_stock_mm"]=float(op.parameters.itemByName("stockToLeave").value.value)*10 if op.parameters.itemByName("useStockToLeave").value.value else 0
        operation_context["compensation_type"]=op.parameters.itemByName("compensationType").value.value
        operation_context["finishing_passes"]=bool(op.parameters.itemByName("doFinishingPasses").value.value)
        operation_context["multiple_passes"]=bool(op.parameters.itemByName("doMultiplePasses").value.value)
    if op.strategy=="drill" and operation_context.get("cycle_type") not in {"drilling","chip-breaking","deep-drilling"}:capabilities["mode"]="baseline"
    if op.strategy=="bore" and (operation_context.get("multiple_passes") or operation_context.get("finishing_passes") or operation_context.get("compensation_type")!="computer"):capabilities["mode"]="baseline"
    machine=machine_limits(setup)
    identity={"operation_id":op.operationId,"strategy":op.strategy,"tool":tool,"parameters":expressions,"machine":machine,"operation_context":operation_context}
    fingerprint=hashlib.sha256(json.dumps(identity,sort_keys=True).encode()).hexdigest()
    return {"operation":{"id":op.operationId,"name":op.name,"strategy":op.strategy},"tool":tool,"preset_id":preset.id if preset else None,
            "machine":machine,"parameters":parameters,"operation_context":operation_context,"capabilities":capabilities,"supported":capabilities["supported"],"fingerprint":fingerprint,"editing":editor_open}

def send(action,data):
    if palette and palette.isValid:palette.sendInfoToHTML(action,json.dumps(data))

def update():
    try:send("context",context())
    except Exception as e:send("error",{"error":str(e),"context_error":True})

class Selection(adsk.core.ActiveSelectionEventHandler):
    def notify(self,args):update()
class Starting(adsk.core.ApplicationCommandEventHandler):
    def notify(self,args):
        global preview,generation,editor_open
        if args.commandId=="IronEditOperation":
            current_operation()
            preview=None;generation+=1;editor_open=True
        update()
class Terminated(adsk.core.ApplicationCommandEventHandler):
    def notify(self,args):
        global target,preview,generation,editor_open
        if args.commandId=="IronEditOperation":target=None;preview=None;generation+=1;editor_open=False;update()
class DocumentChanged(adsk.core.DocumentEventHandler):
    def notify(self,args):update()

class Result(adsk.core.CustomEventHandler):
    def notify(self,args):
        global busy,preview
        busy=False
        result=json.loads(args.additionalInfo)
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
            if args.action=="read":args.returnData=json.dumps(context());return
            if args.action=="calculate":
                if busy:raise ValueError("Calculation is already running")
                ctx=context()
                if not ctx["operation"]:raise ValueError("Select an existing operation first")
                if not ctx.get("editing"):raise ValueError("Open the selected operation editor first")
                if not ctx.get("supported"):raise ValueError("This operation strategy is not supported yet")
                config=json.loads((root/"runtime.json").read_text())
                generation+=1;gen=generation;preview=None
                request={**data,"strategy":ctx["operation"]["strategy"],"tool":ctx["tool"],"machine_limits":ctx["machine"]["limits"],"operation_context":ctx["operation_context"],"capabilities":ctx["capabilities"]}
                busy=True
                def work():
                    try:
                        env=os.environ.copy();env.pop("PYTHONHOME",None);env["PYTHONPATH"]=config["repo"];env["FUSION_CAM_CONFIG_ROOT"]=config.get("config_root",config["repo"])
                        run=subprocess.run([config["python"],"-m","mymill_feeds.panel_cli"],input=json.dumps(request),capture_output=True,text=True,timeout=30,cwd=config["repo"],env=env)
                        payload=json.loads(run.stdout) if run.stdout else {"ok":False,"error":run.stderr[-1000:] or "Calculator failed"}
                    except Exception as e:payload={"ok":False,"error":str(e)}
                    app.fireCustomEvent(EVENT_ID,json.dumps({"payload":payload,"generation":gen,"fingerprint":ctx["fingerprint"]}))
                threading.Thread(target=work,daemon=True).start();args.returnData=json.dumps({"started":True});return
            if args.action=="apply":
                ctx=context()
                if not ctx.get("editing"):raise ValueError("Open the selected operation editor before applying")
                if not preview or preview["fingerprint"]!=ctx.get("fingerprint"):raise ValueError("Tool or operation changed; calculate again before applying")
                op=target;values=preview["payload"]["preset"]
                # Keep the selected preset; override only this operation's cutting data.
                old={p.name:p.expression for p in op.parameters}
                baseline=preview["payload"].get("mode")=="baseline"
                updates=baseline_updates(ctx["capabilities"],values) if baseline else operation_updates(op.strategy,values,ctx["capabilities"])
                if not baseline and op.strategy=="contour2d" and not ctx["operation_context"].get("roughing_passes"):
                    updates.pop("maximumStepover",None)
                if op.parameters.itemByName("doMultipleDepths") is None:updates.pop("doMultipleDepths",None)
                try:
                    for n,expr in updates.items():op.parameters.itemByName(n).expression=expr
                    checks=list(values["readback"].items()) if baseline else [("tool_spindleSpeed",values["spindle_speed_rpm"]),("tool_feedPlunge",values["plunge_feedrate_mm_min"])]
                    if not baseline and op.strategy!="drill":
                        _,depth,width=STRATEGIES.get(op.strategy,(None,ctx["capabilities"]["depth_parameter"],ctx["capabilities"]["width_parameter"]))
                        checks.extend([("tool_feedCutting",values["cutting_feedrate_mm_min"]),(depth,values["doc_mm"]/10)])
                        if width and width in updates:checks.append((width,values["woc_mm"]/10))
                    for n,expected in checks:
                        actual=float(op.parameters.itemByName(n).value.value)
                        if abs(actual-expected)>max(1e-7,abs(expected)*1e-7):raise ValueError(f"Fusion readback mismatch for {n}: {actual} versus {expected}; operation restored")
                except Exception:
                    for n in updates:op.parameters.itemByName(n).expression=old[n]
                    raise
                preview=None;args.returnData=json.dumps({"applied":True,"operation_override":True,"context":context()});return

        except Exception as e:
            print(traceback.format_exc());args.returnData=json.dumps({"error":str(e) or type(e).__name__,"context_error":args.action=="read"})

class OpenPanel(adsk.core.CommandCreatedEventHandler):
    def notify(self,args):show_panel()

def bind(event,handler):event.add(handler);bindings.append((event,handler))
def show_panel():
    global palette
    if palette and palette.isValid:palette.isVisible=True;update();return
    palette=ui.palettes.add(PALETTE_ID,"Cutting data",(root/"panel.html").as_uri()+"?v="+str((root/"panel.html").stat().st_mtime_ns),True,True,True,350,750,True)
    palette.dockingState=adsk.core.PaletteDockingStates.PaletteDockStateRight
    bind(palette.incomingFromHTML,Read())

def run(context_arg):
    global custom_event
    custom_event=app.registerCustomEvent(EVENT_ID);bind(custom_event,Result())
    for event,h in [(ui.activeSelectionChanged,Selection()),(ui.commandStarting,Starting()),(ui.commandTerminated,Terminated()),(app.documentActivated,DocumentChanged())]:bind(event,h)
    definition=ui.commandDefinitions.itemById(COMMAND_ID) or ui.commandDefinitions.addButtonDefinition(COMMAND_ID,"Cutting data","Calculate cutting data for the selected operation")
    bind(definition.commandCreated,OpenPanel())
    toolbar=ui.allToolbarPanels.itemById("CAMManagePanel")
    if toolbar and not toolbar.controls.itemById(COMMAND_ID):toolbar.controls.addCommand(definition)
    show_panel()

def stop(context_arg=None):
    global generation,busy,preview,target,editor_open
    generation+=1;busy=False;preview=None;target=None;editor_open=False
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
