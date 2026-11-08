"""Exact native profile context and request wiring without a Fusion process."""
import ast
from copy import deepcopy
import hashlib
import json
import math
from pathlib import Path
from types import SimpleNamespace as NS

import pytest

from fusion_addins.MymillCuttingData.operation_contract import STRATEGIES
from fusion_addins.MymillCuttingData.finish_context import native_finish_context
from mymill_feeds import fusion_tool_types


SOURCE = Path(__file__).parents[1]/"fusion_addins/MymillCuttingData/MymillCuttingData.py"


class FloatValue:
    def __init__(self, value, unit_type=1):
        self.value, self.type = value, unit_type


class Parameter:
    def __init__(self, name, value):
        self.name, self.title, self.expression = name, name, repr(value)
        self.value = FloatValue(value) if isinstance(value, (int, float)) and not isinstance(value, bool) else NS(value=value)
        self.isEnabled = self.isEditable = self.isVisible = True
        self.isDeprecated = False


class Parameters:
    def __init__(self, values):
        self.values = {k:Parameter(k,v) for k,v in values.items()}

    def itemByName(self, name):
        return self.values.get(name)

    def __iter__(self):
        return iter(self.values.values())


class Cylinder:
    def __init__(self, radius=.635635):
        self.radius = radius
        self.origin=NS(x=1,y=2,z=3)
        self.axis=NS(x=0,y=0,z=1)

    @classmethod
    def cast(cls, value):
        return value if isinstance(value, cls) else None


def functions(*names, extra=None, include_read=False):
    tree=ast.parse(SOURCE.read_text())
    nodes=[n for n in tree.body if isinstance(n,ast.FunctionDef) and n.name in names]
    if include_read:
        nodes.append(next(n for n in tree.body if isinstance(n,ast.ClassDef) and n.name=="Read"))
    scope={"json":json,"hashlib":hashlib,"math":math}
    if extra:scope.update(extra)
    exec(compile(ast.Module(body=nodes,type_ignores=[]),str(SOURCE),"exec"),scope)
    return scope


def basic_values(**changes):
    return {"topHeight_value":2.4,"bottomHeight_value":2.2,
            "topHeight_mode":"from stock top","bottomHeight_mode":"from surface top",
            "useEvenStepdowns":False,"maximumStepdown":.2,
            "tool_spindleSpeed":4000,"tool_feedCutting":1000,**changes}


def fixture_context(strategy="face", values=None, *, profile_controls=None, tool_type="flat end mill"):
    record={"guid":"tool","type":tool_type,"unit":"millimeters",
            "geometry":{"DC":6.35,"LCF":26,"LB":28,"NOF":3}}
    op=NS(operationId=42,strategy=strategy,name="Example",parameters=Parameters(values or basic_values()),
          tool=NS(toJson=lambda:json.dumps(record)),toolPreset=None)
    category=NS(name=strategy,isMillingStrategy=True)
    setup=NS(allOperations=[op],operations=NS(compatibleStrategies=[category]))
    cam=NS(setups=[setup])
    reads=[]
    def no_geometry(*args,**kwargs):
        raise AssertionError("Profile context must not reconstruct stock geometry")
    capabilities={"mode":"baseline","model_profile":None,"supported":True,
                  "profile_controls":profile_controls or {
                      "doc":{"role":"command","parameter":"maximumStepdown"},
                      "woc":{"role":"assumption","parameter":None}}}
    fake_adsk=NS(cam=NS(CAM=NS(cast=lambda value:value),FloatParameterValue=FloatValue),
                 core=NS(Cylinder=Cylinder))
    runtime={"repo":"/test/frozen-calculator-v1","native_sha256":"test-native"}
    class RuntimeRoot:
        def __truediv__(self,name):
            assert name=="runtime.json"
            return NS(read_text=lambda:json.dumps(runtime))
    scope=functions("parameter_value","finite_number","scalar_parameter_schema","native_depth_context","native_cycle_depth_context","bore_geometry",
                    "adaptive_geometry","thread_geometry","operation_fingerprint","context",extra={
        "root":RuntimeRoot(),"test_runtime":runtime,
        "adsk":fake_adsk,"app":NS(activeDocument=NS(products=NS(itemByProductType=lambda name:cam))),
        "current_operation":lambda:op,"target":None,"editor_open":False,
        "STRATEGIES":STRATEGIES,"tool_values_contract":object(),
        "insert_metadata":NS(read=lambda tool:{},read_facing=lambda tool:{}),
        "tool_store":NS(read=lambda tool,contract:{}),
        "discover":lambda *args:deepcopy(capabilities),
        "capability_contract":NS(palette_family=lambda tool:"flat_endmill",tool_types=fusion_tool_types,
                                 tool_mode_family=lambda tool:"flat_endmill"),
        "operation_modes":NS(operation_mode_capabilities=lambda *args:{"supported_modes":["default"]}),
        "entry_contract":NS(ramp_context=lambda *args:{"enabled":False}),
        "machine_limits":lambda setup:{"limits":{},"name":"machine","notes":[]},
        "machining_time":lambda *args:None,
        "intensity_store":NS(read=lambda op:reads.append("legacy_intensity") or 50,
                             write=lambda *args:(_ for _ in ()).throw(AssertionError("No migration write"))),
        "job_store":NS(read=lambda *args:{"cutting_profile":"facing","cut_load_percent":70}),
        "geometry_contract":NS(collect_contour_geometry=no_geometry,collect_facing_geometry=no_geometry),
        "contour_geometry_contract":NS(classify_finishing_contours=no_geometry),
        "path_feed_contract":NS(selected_path_feed_context=lambda *args:{"feed_reference_assumption":"SDK duck linear path"}),
        "contour_direction_contract":NS(classify_finishing_contours=no_geometry),
        "finish_contract":NS(native_finish_context=native_finish_context),
    })
    return scope,op,reads


def test_exact_context_invalidates_result_for_new_calculator_and_retains_settings():
    scope,op,_=fixture_context()
    before=scope["context"](op)
    scope["test_runtime"]["repo"]="/test/frozen-calculator-v2"
    after=scope["context"](op)
    assert after["fingerprint"]!=before["fingerprint"]
    assert after["saved_settings"]==before["saved_settings"]
    assert after["tool"]==before["tool"]
    assert after["parameters"]==before["parameters"]


@pytest.mark.parametrize("strategy", ["face","contour2d","model_area_clearance","parallel"])
def test_profile_context_does_not_collect_or_infer_stock(strategy):
    scope,op,reads=fixture_context(strategy,basic_values(doRoughingPasses=False))
    result=scope["context"](op)
    context=result["operation_context"]
    assert "contour_geometry" not in context and "facing" not in context and "radial_stock_mm" not in context
    assert context["cut_depth_mm"]==pytest.approx(2)
    assert context["cut_depth_basis"]=="native_programmed_height_limits"
    assert context["even_stepdowns"] is False
    assert result["saved_settings"]=={"cutting_profile":"facing","cut_load_percent":70}
    assert reads==["legacy_intensity"]
    assert result["capabilities"]["profile_scope"]=={"mode":"model"}


def test_unknown_ordinary_milling_strategy_can_take_an_explicit_profile_despite_legacy_mode():
    scope,op,_=fixture_context("new_native_strategy")
    result=scope["context"](op)
    assert result["capabilities"]["mode"]=="baseline"
    assert result["capabilities"]["profile_scope"]=={"mode":"model"}


def test_circular_strategy_is_not_mislabeled_as_a_bore_with_known_helix_geometry():
    controls={"doc":{"role":"assumption","parameter":None},"woc":{"role":"assumption","parameter":None}}
    scope,op,_=fixture_context("circular",profile_controls=controls)
    result=scope["context"](op)
    assert result["capabilities"]["profile_scope"]["mode"]=="source_data"
    assert "contact-circle and helix" in result["capabilities"]["profile_scope"]["reason"]
    assert "hole_diameter_mm" not in result["operation_context"]


def test_native_entrypoint_no_longer_loads_stock_geometry_contracts():
    tree=ast.parse(SOURCE.read_text())
    loaded=[n.value.args[1].value for n in tree.body if isinstance(n,ast.Assign)
            and isinstance(n.value,ast.Call) and isinstance(n.value.func,ast.Name)
            and n.value.func.id=="load_contract" and len(n.value.args)>1
            and isinstance(n.value.args[1],ast.Constant)]
    assert "geometry_context.py" not in loaded
    assert "path_feed_context.py" in loaded and "contour_geometry.py" in loaded


def test_native_selected_path_metadata_is_forwarded_and_fingerprinted():
    scope,op,_=fixture_context("contour2d",basic_values(doRoughingPasses=False))
    calls=[]
    path={"kind":"internal_circle","validated":True,"contact_diameter_mm":12.7,
          "geometry_fingerprint":"first","linear_load_approximation":True}
    def selected(*args):
        calls.append(args)
        return {"path_feed":deepcopy(path)}
    scope["path_feed_contract"]=NS(selected_path_feed_context=selected)
    first=scope["context"](op)
    assert first["operation_context"]["path_feed"]==path
    assert calls[0][0] is op and calls[0][2]["geometry"]["DC"]==6.35
    assert calls[0][3] is scope["adsk"]
    assert calls[0][4] is scope["contour_direction_contract"].classify_finishing_contours
    path["geometry_fingerprint"]="changed_selected_trim"
    second=scope["context"](op)
    assert first["fingerprint"]!=second["fingerprint"]


def test_unresolved_selected_circle_sets_source_data_scope_with_visible_reason():
    scope,op,_=fixture_context("contour2d")
    scope["path_feed_contract"]=NS(selected_path_feed_context=lambda *args:{
        "profile_model_unavailable_reason":"Selected circular placement is unresolved. Retain source data.",
        "feed_reference_assumption":"No established contact circle."})
    result=scope["context"](op)
    assert result["capabilities"]["profile_scope"]["mode"]=="source_data"
    assert "circular placement" in result["capabilities"]["profile_scope"]["reason"]
    assert result["operation_context"]["feed_reference_assumption"]


def test_scalar_discovery_does_not_evaluate_cad_selection_value_properties():
    class GeometryValue:
        @property
        def value(self):
            raise AssertionError("CAD selections must not be evaluated for control discovery")
    parameters=Parameters({"maximumStepdown":.2,"stockContours":None})
    parameters.values["stockContours"].value=GeometryValue()
    scope=functions("scalar_parameter_schema",extra={"adsk":NS(cam=NS(FloatParameterValue=FloatValue))})
    schema=scope["scalar_parameter_schema"](parameters)
    assert [p["name"] for p in schema]==["maximumStepdown"]
    assert schema[0]["value"]==.2 and schema[0]["unit_type"]==1


@pytest.mark.parametrize("mode", ["from contour","from hole bottom","from hole top","to chamfer width"])
def test_per_selection_placeholder_heights_do_not_fake_a_cut_depth(mode):
    scope,op,_=fixture_context(values=basic_values(bottomHeight_value=0,bottomHeight_mode=mode))
    context=scope["context"](op)["operation_context"]
    assert context["programmed_top_mm"]==24 and context["programmed_bottom_mm"]==0
    assert "cut_depth_mm" not in context
    assert "separately" in context["cut_depth_unavailable_reason"]


@pytest.mark.parametrize("role", ["assumption","helix_pitch","none"])
def test_profile_contact_or_pitch_is_not_an_ordinary_depth_limit(role):
    scope,op,_=fixture_context(profile_controls={"doc":{"role":role,"parameter":"threadPitch"},"woc":{}})
    context=scope["context"](op)["operation_context"]
    assert "cut_depth_mm" not in context and "depth_parameter" not in context


@pytest.mark.parametrize("top,bottom", [(float("nan"),0),(2,float("inf")),(True,0),(2,2),(1,2)])
def test_invalid_or_nonpositive_native_height_span_is_not_repaired(top,bottom):
    scope=functions("parameter_value","finite_number","native_depth_context")
    op=NS(parameters=Parameters(basic_values(topHeight_value=top,bottomHeight_value=bottom)))
    assert "cut_depth_mm" not in scope["native_depth_context"](op,{"doc":{"role":"command","parameter":"maximumStepdown"}})


def test_profile_adaptive_peak_ratio_is_read_from_native_controls_without_stock():
    controls={"doc":{"role":"command","parameter":"maximumStepdown"},"woc":{"role":"command","parameter":"optimalLoad"}}
    values=basic_values(optimalLoad=.2,maximumLoad=.22,loadDeviation=.02)
    scope,op,_=fixture_context("model_area_clearance",values,profile_controls=controls)
    context=scope["context"](op)["operation_context"]
    assert context["nominal_load_mm"]==2 and context["maximum_load_mm"]==pytest.approx(2.2)
    assert context["load_deviation_mm"]==pytest.approx(.2)
    assert context["peak_to_nominal_ratio"]==pytest.approx(1.1)
    assert context["load_deviation_ratio"]==pytest.approx(.1)
    assert "contour_geometry" not in context and "facing" not in context


def test_drill_programmed_depth_is_read_even_without_an_ordinary_doc_command():
    values=basic_values(cycleType="deep-drilling",drillTipThroughBottom=False)
    controls={"doc":{"role":"none","parameter":None},"woc":{"role":"none","parameter":None}}
    scope,op,_=fixture_context("drill",values,profile_controls=controls,tool_type="drill")
    context=scope["context"](op)["operation_context"]
    assert context["hole_depth_status"]=="evaluated"
    assert context["hole_depth_mm"]==pytest.approx(2)
    assert context["hole_depth_basis"]=="native_programmed_height_limits"
    assert "cut_depth_mm" not in context and "depth_parameter" not in context


@pytest.mark.parametrize("bottom_mode",["from hole bottom","to chamfer width"])
def test_actual_drill_and_spot_placeholders_require_declared_depth_not_peck_guess(bottom_mode):
    values=basic_values(cycleType="chip-breaking",drillTipThroughBottom=False,
                        topHeight_mode="from hole top",bottomHeight_mode=bottom_mode,
                        topHeight_value=0,bottomHeight_value=0,
                        peckingDepth=.1625,accumulatedPeckingDepth=1.625,startingDepth=.65)
    controls={"doc":{"role":"none","parameter":None},"woc":{"role":"none","parameter":None}}
    scope,op,_=fixture_context("drill",values,profile_controls=controls,tool_type="drill")
    context=scope["context"](op)["operation_context"]
    assert context["hole_depth_status"]=="unavailable"
    assert "selected holes" in context["hole_depth_unavailable_reason"]
    assert "hole_depth_mm" not in context and "cut_depth_mm" not in context


@pytest.mark.parametrize("changes",[
    {"drillTipThroughBottom":True},{"drillTipThroughBottom":None},
    {"bottomHeight_value":float("nan")},{"bottomHeight_value":2.5},
    {"topHeight_mode":None},{"cycleType":"break-through-drilling"},
])
def test_unresolved_cycle_depth_semantics_are_not_repaired(changes):
    values=basic_values(**{"cycleType":"drilling","drillTipThroughBottom":False,**changes})
    scope=functions("parameter_value","finite_number","native_cycle_depth_context")
    out=scope["native_cycle_depth_context"](NS(parameters=Parameters(values)))
    assert out["hole_depth_status"]=="unavailable"
    assert "hole_depth_mm" not in out and out["hole_depth_unavailable_reason"]


def bore_values(**changes):
    faces=[NS(geometry=Cylinder(),isParamReversed=True)]
    return basic_values(**{"circularFaces":faces,"compensationType":"computer","doFinishingPasses":False,
                           "doMultiplePasses":False,"useStockToLeave":True,"stockToLeave":.01,
                           "threadPitch":.2,**changes})


def test_bore_programmed_outgoing_offset_is_kinematics_not_incoming_profile_woc():
    controls={"doc":{"role":"helix_pitch","parameter":"threadPitch"},"woc":{"role":"assumption","parameter":None}}
    scope,op,_=fixture_context("bore",bore_values(),profile_controls=controls)
    result=scope["context"](op);context=result["operation_context"]
    assert context["hole_diameter_mm"]==pytest.approx(12.7127)
    assert context["contact_diameter_mm"]==pytest.approx(12.5127)
    assert context["outgoing_radial_stock_mm"]==pytest.approx(.1)
    assert context["path_feed"]["validated"] is True
    assert context["path_feed"]["contact_diameter_mm"]==pytest.approx(12.5127)
    assert context["path_feed"]["contact_diameters_mm"]==pytest.approx([12.5127])
    assert context["path_feed"]["incoming_engagement_inferred"] is False
    assert "radial_stock_mm" not in context and "woc_mm" not in context and "cut_depth_mm" not in context
    assert result["capabilities"]["profile_scope"]=={"mode":"model"}


@pytest.mark.parametrize("use_offset,offset,expected",[
    (False,.4,[10,14,18]),
    (True,.01,[9.8,13.8,17.8]),
    (True,.025,[9.5,13.5,17.5]),
])
def test_bore_keeps_every_distinct_programmed_contact_diameter_for_helical_kinematics(use_offset,offset,expected):
    faces=[NS(geometry=Cylinder(radius),isParamReversed=True) for radius in [.9,.5,.7,.5]]
    values=bore_values(circularFaces=faces,useStockToLeave=use_offset,stockToLeave=offset)
    scope,op,_=fixture_context("bore",values)
    context=scope["context"](op)["operation_context"]
    path=context["path_feed"]
    assert path["contact_diameters_mm"]==pytest.approx(expected)
    assert path["contact_diameter_mm"]==pytest.approx(min(expected))
    assert path["incoming_engagement_inferred"] is False
    assert "radial_stock_mm" not in context and "woc_mm" not in context


def test_bore_nonminimum_contact_circle_change_invalidates_geometry_and_context_identity():
    faces=[NS(geometry=Cylinder(radius),isParamReversed=True) for radius in [.5,.7]]
    scope,op,_=fixture_context("bore",bore_values(circularFaces=faces))
    before=scope["context"](op)
    faces[1].geometry.radius=.8
    after=scope["context"](op)
    old_path=before["operation_context"]["path_feed"];new_path=after["operation_context"]["path_feed"]
    assert old_path["contact_diameter_mm"]==new_path["contact_diameter_mm"]
    assert old_path["contact_diameters_mm"]!=new_path["contact_diameters_mm"]
    assert old_path["geometry_fingerprint"]!=new_path["geometry_fingerprint"]
    assert before["fingerprint"]!=after["fingerprint"]


@pytest.mark.parametrize("changes,reason", [
    ({"compensationType":"in control"},"computer compensation"),
    ({"doFinishingPasses":True},"per-pass kinematics"),
    ({"doMultiplePasses":True},"per-pass kinematics"),
    ({"stockToLeave":.4},"wider than the cutter"),
    ({"circularFaces":[]},"Select internal cylindrical"),
    ({"circularFaces":[NS(geometry=Cylinder(),isParamReversed=False)]},"internal cylindrical"),
    ({"circularFaces":[NS(geometry=object(),isParamReversed=True)]},"internal cylindrical"),
])
def test_unmodeled_bore_scope_is_visible_and_actionable(changes,reason):
    scope,op,_=fixture_context("bore",bore_values(**changes))
    result=scope["context"](op)
    assert result["capabilities"]["profile_scope"]["mode"]=="source_data"
    assert reason in result["capabilities"]["profile_scope"]["reason"]
    assert reason in result["operation_context"]["profile_model_unavailable_reason"]


def test_thread_feature_metadata_is_not_guessed_from_a_minor_diameter_and_pitch():
    values=bore_values(auto_hasThreadData=False,threadPitch=.15)
    scope,op,_=fixture_context("thread",values,tool_type="thread mill")
    result=scope["context"](op);context=result["operation_context"]
    assert context["pitch_mm"]==pytest.approx(1.5)
    assert context["selected_diameter_mm"]==pytest.approx(12.7127)
    assert "major_diameter_mm" not in context and "major_diameter_estimated" not in context
    assert result["capabilities"]["profile_scope"]["mode"]=="source_data"
    assert "native feature data" in result["capabilities"]["profile_scope"]["reason"]


def test_thread_native_major_diameter_retains_kinematics_with_no_stock_assumption():
    values=bore_values(auto_hasThreadData=True,auto_threadMajorDiameter=1.4,threadPitch=.15)
    scope,op,_=fixture_context("thread",values,tool_type="thread mill")
    result=scope["context"](op);context=result["operation_context"]
    assert context["major_diameter_mm"]==14 and context["pitch_mm"]==pytest.approx(1.5)
    assert "radial_stock_mm" not in context
    assert result["capabilities"]["profile_scope"]=={"mode":"model"}


def request_scope(tmp_path, *, batch):
    op=NS(operationId=42,strategy="parallel")
    context={"operation":{"id":42,"strategy":"parallel"},"supported":True,"editing":True,
             "fingerprint":"current","tool":{"guid":"native"},"machine":{"limits":{"max_rpm":4000}},
             "operation_context":{"declared_source":"native"},
             "capabilities":{"profile_controls":{"doc":{"role":"assumption"}}},
             "tool_values":{"stickout_mm":20,"flutes":3}}
    captured=[];events=[]
    class Thread:
        def __init__(self,target,daemon):self.target=target
        def start(self):self.target()
    def calculate(config,command,text,timeout):
        captured.append((json.loads(text),command));return NS(stdout=json.dumps({"ok":True}),stderr="")
    (tmp_path/"runtime.json").write_text(json.dumps({"repo":"runtime","python":"python"}))
    scope=functions("profile_operation_request",include_read=True,extra={
        "adsk":NS(core=NS(HTMLEventHandler=object)),"busy":False,"preview":None,"generation":0,
        "current_operation":lambda:op,"document_key":lambda:"doc","cam_operations":lambda:[(None,op)],
        "context":lambda *args:deepcopy(context),"target":op,"root":tmp_path,"threading":NS(Thread=Thread),
        "calculator":NS(run=calculate),"EVENT_ID":"result","app":NS(fireCustomEvent=lambda *args:events.append(args)),
        "traceback":NS(format_exc=lambda:"trace"),
        "start_dashboard_worker":lambda data,action:captured.append((data,action)),
    })
    settings={"cutting_profile":"wall_finishing","cut_load_percent":73,
              "tool_values":{"stickout_mm":18},"strategy":"injected",
              "operation_context":{"incoming_stock":"injected"},"capabilities":{"mode":"injected"},
              "tool":{"guid":"injected"},"machine_limits":{"max_rpm":999999}}
    data=({"document_id":"doc","operations":[{"id":"42","revision":"r1","settings":settings}]}
          if batch else settings)
    args=NS(action="calculate_batch" if batch else "calculate",data=json.dumps(data))
    scope["Read"]().notify(args)
    assert json.loads(args.returnData)=={"started":True}
    request=captured[0][0]["jobs"][0]["request"] if batch else captured[0][0]
    return request,scope,events


@pytest.mark.parametrize("batch",[False,True])
def test_exact_native_single_and_batch_handlers_forward_profile_choices_but_own_context(tmp_path,batch):
    request,scope,events=request_scope(tmp_path,batch=batch)
    assert request["cutting_profile"]=="wall_finishing" and request["cut_load_percent"]==73
    assert request["strategy"]=="parallel" and request["tool"]=={"guid":"native"}
    assert request["machine_limits"]=={"max_rpm":4000}
    assert request["operation_context"]=={"declared_source":"native"}
    assert request["capabilities"]=={"profile_controls":{"doc":{"role":"assumption"}}}
    assert request["tool_values"]=={"stickout_mm":18,"flutes":3}
    assert scope["busy"] and (bool(events) is (not batch))


def test_profile_catalog_is_requested_only_through_headless_worker():
    calls=[]
    scope=functions(include_read=True,extra={"adsk":NS(core=NS(HTMLEventHandler=object)),
        "start_dashboard_worker":lambda data,action:calls.append((data,action))})
    args=NS(action="catalog",data="{}")
    scope["Read"]().notify(args)
    assert calls==[({"action":"catalog"},"catalog")]
    assert json.loads(args.returnData)=={"started":True}


def test_active_independent_native_cusp_goal_sets_visible_source_data_scope():
    scope,op,_=fixture_context("parallel",basic_values(stepover=.2,cuspHeightStepover=.001))
    result=scope["context"](op)
    assert result["capabilities"]["profile_scope"]["mode"]=="source_data"
    assert "cuspHeightStepover" in result["capabilities"]["profile_scope"]["reason"]
    assert result["operation_context"]["native_finish_contract"]["numeric_pass_bounds_inferred"] is False


def test_default_derived_native_cusp_readback_keeps_profile_modelable():
    scope,op,_=fixture_context("parallel",basic_values(stepover=.2,cuspHeightStepover=.001))
    op.parameters.values["cuspHeightStepover"].expression="distToCusp(tool_cornerRadius; stepover; Math.PI/4)"
    result=scope["context"](op)
    assert result["capabilities"]["profile_scope"]=={"mode":"model"}
    assert result["operation_context"]["native_finish_contract"]["status"]=="derived_readbacks"
