"""Worker and exact production batch handler contracts without a Fusion runtime."""
import importlib.util,json,sys,types
from pathlib import Path
from types import SimpleNamespace
import pytest
from mymill_feeds.workspace_cli import calculate_batch,catalog
from mymill_feeds.panel_cli import calculate_operation
from fusion_addins.MymillCuttingData.capabilities import baseline_updates
from fusion_addins.MymillCuttingData.operation_contract import apply_cutting_result


def request():
    return {"strategy":"adaptive2d","aggressiveness":50,"max_doc_mm":3,"max_woc_mm":1.27,"material":"aluminum","machine_profile":"mymill","tool":{"type":"flat end mill","BMC":"carbide","unit":"millimeters","geometry":{"DC":6.35,"NOF":3,"LCF":18,"LB":25}}}


def test_batch_isolates_failed_calculation_and_preserves_revision():
    bad=request();bad.update(max_doc_mm=100,min_doc_mm=100)
    result=calculate_batch([{"id":"bad","fingerprint":"a","revision":"v1","request":bad},{"id":"good","fingerprint":"b","revision":"v2","request":request()}])
    assert not result[0]["payload"]["ok"] and result[1]["payload"]["ok"]
    assert result[1]["revision"]=="v2"


def test_dashboard_machine_overrides_do_not_expand_setup_limits():
    r=request();r["machine_limits"]={"max_rpm":2200,"max_feed_mm_min":500};r["machine_overrides"]={"max_rpm":4000,"max_feed_mm_min":2000}
    result=calculate_batch([{"id":"a","fingerprint":"f","request":r}])[0]["payload"]
    assert result["result"]["rpm"]<=2200.00001 and result["result"]["feed_mm_min"]<=500.00001
    r["machine_overrides"]={"max_rpm":float("nan")}
    assert not calculate_batch([{"id":"a","fingerprint":"f","request":r}])[0]["payload"]["ok"]


def test_profile_catalog_uses_installed_profiles():
    c=catalog();assert any(m["id"]=="mymill" for m in c["machines"])
    assert any(m["id"]=="aluminum" for m in c["materials"])

@pytest.fixture
def bridge(monkeypatch):
    adsk=types.ModuleType("adsk");core=types.ModuleType("adsk.core");cam=types.ModuleType("adsk.cam");fusion=types.ModuleType("adsk.fusion")
    for name in ["ActiveSelectionEventHandler","ApplicationCommandEventHandler","DocumentEventHandler","CustomEventHandler","HTMLEventHandler","CommandCreatedEventHandler"]:setattr(core,name,type(name,(),{}))
    core.Application=SimpleNamespace(get=lambda:SimpleNamespace(userInterface=SimpleNamespace(),activeDocument=None))
    adsk.core=core;adsk.cam=cam;adsk.fusion=fusion
    for module in [adsk,core,cam,fusion]:monkeypatch.setitem(sys.modules,module.__name__,module)
    path=Path(__file__).parents[1]/"fusion_addins/MymillCuttingData/MymillCuttingData.py"
    spec=importlib.util.spec_from_file_location("test_dashboard_bridge",path);m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
    m.current_operation=lambda:None;m.document_key=lambda:"doc";m.workspace_snapshot=lambda:{"setups":[]}
    ops=[SimpleNamespace(operationId="one",value=1),SimpleNamespace(operationId="two",value=2)]
    m.real_cam_operations=m.cam_operations
    m.cam_operations=lambda:[(None,op) for op in ops]
    m.context=lambda op:{"fingerprint":"fp-"+op.operationId,"editing":op.operationId=="one","supported":True,"operation":{"id":op.operationId}}
    m.apply_cutting_result=lambda op,ctx,payload,writer:setattr(op,"value",payload["value"])
    m.dashboard_results={op.operationId:{"fingerprint":"fp-"+op.operationId,"revision":"r1","payload":{"value":10}} for op in ops}
    m.test_ops=ops
    return m


def apply(bridge,rows,regenerate=False):
    args=SimpleNamespace(action="apply_batch",data=json.dumps({"document_id":"doc","operations":rows,"regenerate":regenerate}))
    bridge.Read().notify(args);return json.loads(args.returnData)


def test_runtime_update_invalidates_applied_result_without_changing_preferences(bridge,tmp_path):
    bridge.root=tmp_path
    runtime={"repo":"/frozen/calculator-v1","native_sha256":"old-native"}
    path=tmp_path/"runtime.json";path.write_text(json.dumps(runtime))
    preferences={"cutting_profile":"roughing","cut_load_percent":32}
    identity={"operation_id":"one","settings":dict(preferences)}
    before=bridge.operation_fingerprint(identity)
    bridge.context=lambda op:{"fingerprint":bridge.operation_fingerprint(identity),"supported":True,"editing":False}
    bridge.dashboard_results["one"]={"fingerprint":before,"revision":"r1","payload":{"value":10}}
    path.write_text(json.dumps(dict(reversed(list(runtime.items())))))
    assert bridge.operation_fingerprint(identity)==before
    runtime["repo"]="/frozen/calculator-v2";path.write_text(json.dumps(runtime))
    assert bridge.operation_fingerprint(identity)!=before
    result=apply(bridge,[{"id":"one","revision":"r1"}])
    assert "calculate again" in result["results"][0]["error"]
    assert bridge.test_ops[0].value==1
    assert identity["settings"]==preferences
    after=bridge.operation_fingerprint(identity)
    runtime["native_sha256"]="new-native";path.write_text(json.dumps(runtime))
    assert bridge.operation_fingerprint(identity)!=after


def test_palette_docking_failure_keeps_html_requests_connected(bridge):
    handlers=[]
    class Palette:
        isValid=True
        isVisible=True
        incomingFromHTML=SimpleNamespace(add=lambda handler:handlers.append(handler))
        @property
        def dockingState(self):return None
        @dockingState.setter
        def dockingState(self,value):
            assert handlers, "HTML must connect before docking is attempted"
            raise RuntimeError("InternalValidationError : pArea")
    palette=Palette()
    bridge.ui.palettes=SimpleNamespace(itemById=lambda _:None,add=lambda *args:palette)
    bridge.adsk.core.PaletteDockingStates=SimpleNamespace(PaletteDockStateRight=1)
    bridge.show_panel()
    assert bridge.palette is palette and palette.isVisible
    args=SimpleNamespace(action="workspace",data="{}")
    handlers[0].notify(args)
    assert json.loads(args.returnData)=={"setups":[]}


def test_batch_apply_isolates_operations_and_skips_stale_settings(bridge):
    result=apply(bridge,[{"id":"one","revision":"r1"},{"id":"two","revision":"stale"}])
    assert bridge.test_ops[0].value==10 and bridge.test_ops[1].value==2
    assert result["results"][0]["applied"] and "error" in result["results"][1]
    assert "one" not in bridge.dashboard_results and "two" in bridge.dashboard_results


def test_open_editor_blocks_other_operation_apply(bridge):
    bridge.editor_open=True
    result=apply(bridge,[{"id":"one","revision":"r1"},{"id":"two","revision":"r1"}])
    assert bridge.test_ops[0].value==10 and bridge.test_ops[1].value==2
    assert "open editor" in result["results"][1]["error"]


def test_document_change_rejects_whole_apply_before_any_write(bridge):
    bridge.document_key=lambda:"other"
    result=apply(bridge,[{"id":"one","revision":"r1"}])
    assert "Document changed" in result["error"] and bridge.test_ops[0].value==1


def test_operation_changes_and_failed_apply_preserve_neighbors(bridge):
    bridge.dashboard_results["one"]["fingerprint"]="old"
    result=apply(bridge,[{"id":"one","revision":"r1"}])
    assert "changed" in result["results"][0]["error"] and bridge.test_ops[0].value==1
    assert bridge.test_ops[1].value==2


def test_shared_apply_result_honors_baseline_units_and_field_isolation():
    class Param:
        expression="old"
        value=SimpleNamespace(value=.2)
    p=Param(); untouched=Param()
    op=SimpleNamespace(strategy="parallel",parameters=SimpleNamespace(itemByName=lambda n:p if n=="stepover" else None))
    apply_cutting_result(op,{"capabilities":{"feeds":[],"passes":[{"name":"stepover"}]}},{"mode":"baseline","preset":{"parameter_updates":{"stepover":"2 mm"},"readback":{"stepover":.2}}},baseline_updates)
    assert p.expression=="2 mm" and untouched.expression=="old"


def test_regeneration_receives_only_successfully_applied_operations(bridge):
    called=[];bridge.regenerate_operations=lambda operations:called.extend(operations)
    result=apply(bridge,[{"id":"one","revision":"r1"},{"id":"two","revision":"stale"}],regenerate=True)
    assert called==[bridge.test_ops[0]] and result["generation_note"]=="Regenerating invalid toolpaths in the document."


def test_regeneration_is_deferred_during_native_edit(bridge):
    bridge.editor_open=True
    def forbidden(*args):raise AssertionError("generation during native edit")
    bridge.regenerate_operations=forbidden
    result=apply(bridge,[{"id":"one","revision":"r1"}],regenerate=True)
    assert result["results"][0]["applied"] and "closing" in result["generation_note"]


def test_regeneration_needs_checkbox_and_successful_apply(bridge):
    def forbidden(*args):raise AssertionError("generation without a successful selected Apply")
    bridge.regenerate_operations=forbidden
    assert apply(bridge,[{"id":"one","revision":"r1"}])["generation_note"] is None
    result=apply(bridge,[{"id":"two","revision":"stale"}],regenerate=True)
    assert "error" in result["results"][0] and result["generation_note"] is None


def sdk_cam(bridge):
    calls=[];future=SimpleNamespace(isGenerationCompleted=False,numberOfOperations=2,numberOfCompleted=1)
    cam=SimpleNamespace(generateAllToolpaths=lambda skip_valid:calls.append(("all",skip_valid)) or future,
                        generateToolpath=lambda operations:calls.append(("selected",operations)) or future)
    bridge.app.activeDocument=SimpleNamespace(products=SimpleNamespace(itemByProductType=lambda _:cam))
    bridge.adsk.cam.CAM=SimpleNamespace(cast=lambda x:x)
    return calls,future


def test_regeneration_delegates_invalid_document_paths_to_fusion_and_keeps_progress(bridge):
    calls,future=sdk_cam(bridge)
    bridge.regenerate_operations([bridge.test_ops[0]])
    assert calls==[("all",True)] and bridge.generation_future is future
    assert bridge.generation_status()=={"complete":False,"total":2,"completed":1}


def test_regeneration_does_not_start_for_empty_input(bridge):
    calls,_=sdk_cam(bridge);previous=object();bridge.generation_future=previous
    bridge.regenerate_operations([])
    assert calls==[] and bridge.generation_future is previous


def test_design_without_cam_returns_no_operations(bridge):
    def missing_product(_):raise RuntimeError("failed to find product")
    bridge.app.activeDocument=SimpleNamespace(products=SimpleNamespace(itemByProductType=missing_product))
    bridge.adsk.cam.CAM=SimpleNamespace(cast=lambda x:x)
    assert bridge.active_cam() is None
    assert bridge.real_cam_operations()==[]


def test_machine_configuration_save_roundtrip_and_rejection(tmp_path,monkeypatch):
    from dataclasses import asdict
    from mymill_feeds.workspace_cli import save_machine,MACHINE_FIELDS
    from mymill_feeds.profiles import load_machine_profile
    monkeypatch.setenv("FUSION_CAM_CONFIG_ROOT",str(tmp_path))
    old=asdict(load_machine_profile("pm728vt"))
    values={key:old[key] for key in MACHINE_FIELDS};values["max_rpm"]=old["max_rpm"]-100
    result=save_machine("pm728vt",values,old)
    assert result["ok"] and load_machine_profile("pm728vt").max_rpm==values["max_rpm"]
    with pytest.raises(ValueError,match="changed"):save_machine("pm728vt",values,old)
    current=asdict(load_machine_profile("pm728vt"))
    for bad in [dict(values,max_rpm=float('nan')),dict(values,min_rpm=values['max_rpm']+1)]:
        with pytest.raises(ValueError):save_machine("pm728vt",bad,current)
        assert asdict(load_machine_profile("pm728vt"))==current


def test_editor_change_during_calculation_keeps_unchanged_operation_result(bridge):
    bridge.generation=2;bridge.busy=True;sent=[];bridge.send=lambda action,data:sent.append((action,data))
    row={"id":"one","fingerprint":"fp-one","revision":"r2","payload":{"ok":True,"value":12}}
    result={"dashboard":True,"action":"calculate_batch","generation":1,"document_id":"doc","payload":{"ok":True,"results":[row]}}
    bridge.Result().notify(SimpleNamespace(additionalInfo=json.dumps(result)))
    assert bridge.dashboard_results["one"]["revision"]=="r2" and not bridge.busy
    row["fingerprint"]="changed-inputs"
    bridge.Result().notify(SimpleNamespace(additionalInfo=json.dumps(result)))
    assert "one" not in bridge.dashboard_results
    assert not sent[-2][1]["results"][0]["payload"]["ok"]


def test_catalog_result_is_retained_when_initial_html_delivery_is_missed(bridge):
    # A palette can miss the startup push; subsequent workspace polling needs the data.
    bridge.send=lambda action,data:None
    profiles={"materials":[{"id":"aluminum"}],"machines":[{"id":"mymill"}]}
    message={"dashboard":True,"action":"catalog","payload":{"ok":True,"catalog":profiles}}
    bridge.Result().notify(SimpleNamespace(additionalInfo=json.dumps(message)))
    assert bridge.dashboard_catalog==profiles
    message["payload"]={"ok":False,"error":"Temporary catalog failure"}
    bridge.Result().notify(SimpleNamespace(additionalInfo=json.dumps(message)))
    assert bridge.dashboard_catalog==profiles
    updated={**profiles,"machines":[{"id":"mymill","max_rpm":4000}]}
    message.update(action="save_machine",payload={"ok":True,"catalog":updated})
    bridge.Result().notify(SimpleNamespace(additionalInfo=json.dumps(message)))
    assert bridge.dashboard_catalog==updated


@pytest.mark.parametrize("strategy,kind,flutes,corner,expected",[
    ("adaptive2d","flat end mill",3,0,["default","roughing","hsm"]),
    ("contour2d","flat end mill",1,0,["default","roughing","finishing"]),
    ("contour2d","bull nose end mill",3,.5,["default","roughing","finishing"]),
    ("face","face mill",4,0,["default"]),
    ("bore","flat end mill",3,0,["default"]),
    ("adaptive","flat end mill",3,0,["default","roughing","hsm"]),
])
def test_panel_mode_capabilities_match_engine_tool_family(strategy,kind,flutes,corner,expected):
    from fusion_addins.MymillCuttingData.capabilities import tool_mode_family
    from mymill_feeds.operation_modes import operation_mode_capabilities
    from mymill_feeds.recipe_cli import _tool_from_record
    tool={"type":kind,"BMC":"carbide","unit":"millimeters","geometry":{"DC":6.35,"NOF":flutes,"RE":corner,"LCF":18,"LB":25}}
    parsed,_=_tool_from_record(tool,index=0,default_tool_material="carbide")
    assert operation_mode_capabilities(strategy,tool_mode_family(tool))==operation_mode_capabilities(strategy,parsed.family)
    assert operation_mode_capabilities(strategy,tool_mode_family(tool))["supported_modes"]==expected


def test_live_addin_loads_mode_catalog_without_installed_runtime_config(bridge):
    assert bridge.operation_modes.operation_mode_capabilities("contour2d","flat_endmill")["supported_modes"]==["default","roughing","finishing"]


def test_batch_request_merges_saved_and_entered_tool_values(bridge):
    jobs=[];bridge.start_dashboard_worker=lambda data,action:jobs.append(data)
    for op in bridge.test_ops:op.strategy="adaptive2d"
    bridge.context=lambda op:{"fingerprint":"fp","supported":True,"tool":{"guid":"g"},"machine":{"limits":{}},"operation_context":{},"capabilities":{},"tool_values":{"stickout_mm":20,"flutes":3}}
    args=SimpleNamespace(action="calculate_batch",data=json.dumps({"document_id":"doc","operations":[{"id":"one","revision":"r","settings":{"tool_values":{"stickout_mm":18}}}]}))
    bridge.Read().notify(args)
    assert json.loads(args.returnData)=={"started":True}
    assert jobs[0]["jobs"][0]["request"]["tool_values"]=={"stickout_mm":18,"flutes":3}


def test_job_check_reads_operations_tools_and_post_settings(bridge,tmp_path):
    class Params:
        def __init__(self,values):self.values=values
        def itemByName(self,name):return SimpleNamespace(value=SimpleNamespace(value=self.values[name])) if name in self.values else None
    class Attrs:
        def itemByName(self,group,name):return None
    tool=SimpleNamespace(attributes=Attrs(),toJson=lambda:json.dumps({"guid":"g","type":"flat end mill","unit":"inches","geometry":{"DC":0.25,"LB":1},"post-process":{"number":22,"manual-tool-change":True}}))
    op=SimpleNamespace(operationId=7,name="Rough",strategy="drill",isSuppressed=False,hasToolpath=True,isToolpathValid=False,parameters=Params({"cycleType":"tapping"}),tool=tool)
    bridge.adsk.cam.Operation=SimpleNamespace
    program=SimpleNamespace(name="NC1",postParameters=Params({"useRigidTapping":True}))
    cam=SimpleNamespace(setups=[SimpleNamespace(name="S1",allOperations=[op])],ncPrograms=SimpleNamespace(count=1,item=lambda i:program))
    [row]=bridge.job_operations(cam)
    assert row["tool_number"]==22 and abs(row["tool_diameter_mm"]-6.35)<1e-9 and row["manual_tool_change"] and row["stickout_mm"]==25.4 and row["cycle_type"]=="tapping"
    assert bridge.rigid_tapping_programs(cam)==["NC1"]
    (tmp_path/"tool.tbl").write_text("T22 P22 Z+66 D+6.35 ; end mill\n")
    bridge.active_cam=lambda:cam
    bridge.root=tmp_path;(tmp_path/"runtime.json").write_text(json.dumps({"repo":str(tmp_path),"config_root":str(tmp_path)}))
    result=bridge.check_job()
    assert {i["code"] for i in result["issues"]}>={"manual_tool_change","rigid_tapping","stale_toolpath"}
