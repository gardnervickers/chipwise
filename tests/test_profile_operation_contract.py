from copy import deepcopy
from types import SimpleNamespace

import pytest

from fusion_addins.MymillCuttingData.operation_contract import apply_cutting_result


LENGTHS={"maximumStepdown","stepdown","optimalLoad","maximumStepover","stepover","threadPitch","loadDeviation"}


class Parameter:
    def __init__(self, bank, name, expression="1", *, activation=None, mismatch=False):
        self.bank,self.name,self._expression=bank,name,expression
        self.activation,self.mismatch=activation,mismatch
        self.isEnabled=self.isEditable=True;self.isDeprecated=False

    @property
    def expression(self):return self._expression

    @expression.setter
    def expression(self,value):
        if self.activation and not self.bank[self.activation].value.value:
            raise RuntimeError(f"{self.name} is disabled")
        self.bank.writes.append((self.name,value));self._expression=value

    @property
    def value(self):
        text=self._expression
        if self.name=="maximumLoad":
            value=self.bank["optimalLoad"].value.value+self.bank["loadDeviation"].value.value
        elif text=="true":value=True
        elif text=="false":value=False
        elif text in self.bank:value=self.bank[text].value.value
        elif text=="tool_feedCutting * 0.6":value=self.bank["tool_feedCutting"].value.value*.6
        else:
            value=float(text.split()[0])
            if self.name in LENGTHS:value/=10
        if self.mismatch and self.bank.writes:value+=1
        return SimpleNamespace(value=value)


class Bank(dict):
    def __init__(self):super().__init__();self.writes=[]


def axis(role="assumption",name=None,enable=None):
    return {"role":role,"parameter":name,"enable_updates":enable or {},"source_mm":None}


def variable(role="assumption",name=None,value=None,modeled=1,**extra):
    return {"role":role,"native_parameter":name,"native_value_mm":value,"modeled_value_mm":modeled,**extra}


def fixture(strategy="raster",doc=None,woc=None,names=()):
    bank=Bank()
    for name in {"tool_spindleSpeed","tool_feedCutting","tool_feedPlunge",*names}:
        bank[name]=Parameter(bank,name)
    doc=doc or axis();woc=woc or axis()
    cap={"profile_controls":{"doc":doc,"woc":woc},
         "speed":{"name":"tool_spindleSpeed"},
         "feeds":[{"name":n,"unit_type":3} for n in bank if n.startswith("tool_feed")],"passes":[]}
    ctx={"capabilities":cap,"operation_context":{}}
    op=SimpleNamespace(strategy=strategy,parameters=SimpleNamespace(itemByName=bank.get))
    preset={"spindle_speed_rpm":4000,"cutting_feedrate_mm_min":900,"plunge_feedrate_mm_min":150,
            "doc_mm":5,"woc_mm":2}
    variables={key:variable(d["role"],d["parameter"],5 if key=="doc" and d["parameter"] else 2 if d["parameter"] else None)
               for key,d in (("doc",doc),("woc",woc))}
    result={"ok":True,"preset":preset,"profile_resolution":{"resolved":"boring" if strategy=="bore" else "roughing"},"plan":{"variables":variables}}
    return op,ctx,result,bank


def test_assumptions_write_supported_feeds_without_inventing_native_pass_controls():
    op,ctx,result,bank=fixture()
    written=apply_cutting_result(op,ctx,result,None)
    assert {name for name,_ in bank.writes}=={"tool_spindleSpeed","tool_feedCutting","tool_feedPlunge"}
    assert set(written)=={name for name,_ in bank.writes}
    assert bank["tool_feedCutting"].value.value==900


def test_disabled_depth_is_activated_before_length_and_flags_are_checked():
    op,ctx,result,bank=fixture(doc=axis("command","maximumStepdown",{"doMultipleDepths":"true"}),
                               names=["maximumStepdown","doMultipleDepths"])
    bank["doMultipleDepths"]._expression="false";bank["maximumStepdown"].activation="doMultipleDepths"
    apply_cutting_result(op,ctx,result,None)
    assert bank.writes[0]==("doMultipleDepths","true")
    assert bank["maximumStepdown"].value.value==.5


def test_readback_failure_rolls_back_lengths_before_disabling_their_flags():
    op,ctx,result,bank=fixture(doc=axis("command","maximumStepdown",{"doMultipleDepths":"true"}),
                               names=["maximumStepdown","doMultipleDepths"])
    bank["doMultipleDepths"]._expression="false";bank["maximumStepdown"].activation="doMultipleDepths"
    bank["tool_feedCutting"].mismatch=True
    before={name:p.expression for name,p in bank.items()}
    with pytest.raises(ValueError,match="operation restored"):
        apply_cutting_result(op,ctx,result,None)
    assert {name:p.expression for name,p in bank.items()}==before
    assert bank.writes[-1]==("doMultipleDepths","false")


def test_writable_depth_fixed_by_profile_still_commands_its_fixed_native_value():
    op,ctx,result,bank=fixture(doc=axis("command","maximumStepdown"),names=["maximumStepdown"])
    result["plan"]["variables"]["doc"]["fixed_by_profile"]=True
    apply_cutting_result(op,ctx,result,None)
    assert bank["maximumStepdown"].value.value==.5


def test_fixed_assumed_contact_height_never_writes_chamfer_feature_dimensions():
    op,ctx,result,bank=fixture(strategy="chamfer2d",names=["chamferWidth","chamferTipOffset"])
    result["plan"]["variables"]["doc"]["role"]="fixed"
    apply_cutting_result(op,ctx,result,None)
    assert bank["chamferWidth"].expression==bank["chamferTipOffset"].expression=="1"


@pytest.mark.parametrize("change",[
    {"role":"command","native_parameter":"chamferWidth","native_value_mm":1},
    {"role":"command","native_parameter":"maximumStepdown","native_value_mm":1},
    {"role":"assumption","native_parameter":"maximumStepdown","native_value_mm":1},
    {"role":[]},
])
def test_plan_contract_mismatch_is_rejected_before_any_write(change):
    op,ctx,result,bank=fixture()
    result["plan"]["variables"]["doc"].update(change)
    with pytest.raises(ValueError):apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


def test_feature_pitch_cannot_be_smuggled_in_as_ordinary_stepdown():
    op,ctx,result,bank=fixture(doc=axis("command","threadPitch"),names=["threadPitch"])
    with pytest.raises(ValueError,match="feature geometry"):
        apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


def test_bore_helix_pitch_activates_pitch_mode_and_writes_only_the_pitch_command():
    op,ctx,result,bank=fixture(strategy="bore",doc=axis("helix_pitch","threadPitch",{"useAngle":"false"}),
                               woc=axis("none"),names=["threadPitch","useAngle"])
    bank["useAngle"]._expression="true"
    apply_cutting_result(op,ctx,result,None)
    assert bank.writes[0]==("useAngle","false")
    assert bank["threadPitch"].value.value==.5
    assert not any(name=="doMultipleDepths" for name,_ in bank.writes)


@pytest.mark.parametrize("flag",["doRoughingPasses","doMultiplePasses","useAngle"])
def test_ordinary_width_activation_cannot_add_radial_passes_or_feature_modes(flag):
    op,ctx,result,bank=fixture(woc=axis("command","maximumStepover",{flag:"true"}),
                               names=["maximumStepover",flag])
    with pytest.raises(ValueError,match="activation"):
        apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


def test_finishing_contour_assumes_stock_without_enabling_radial_passes():
    op,ctx,result,bank=fixture(strategy="contour2d",names=["maximumStepover","doRoughingPasses"])
    ctx["operation_context"]["roughing_passes"]=False
    apply_cutting_result(op,ctx,result,None)
    assert bank["maximumStepover"].expression==bank["doRoughingPasses"].expression=="1"


def test_bad_finishing_contour_width_command_is_rejected():
    op,ctx,result,bank=fixture(strategy="contour2d",woc=axis("command","maximumStepover"),names=["maximumStepover"])
    ctx["operation_context"]["roughing_passes"]=False
    with pytest.raises(ValueError,match="radial stock is an assumption"):
        apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


def test_optional_entry_transition_and_ramp_controls_may_be_absent():
    op,ctx,result,bank=fixture()
    result["preset"]["ramp_feedrate_mm_min"]=225;result["ramp_feed"]={"status":"estimated"}
    apply_cutting_result(op,ctx,result,None)
    assert not any(name in {"tool_feedRamp","tool_rampSpindleSpeed","tool_feedEntry","tool_feedExit","tool_feedTransition"} for name,_ in bank.writes)


def test_disabled_feed_and_mm_per_rev_controls_are_not_written_as_mm_per_min():
    op,ctx,result,bank=fixture(names=["tool_feedEntry","tool_feedRamp"])
    next(p for p in ctx["capabilities"]["feeds"] if p["name"]=="tool_feedEntry")["editable"]=False
    next(p for p in ctx["capabilities"]["feeds"] if p["name"]=="tool_feedRamp")["unit_type"]=1
    result["preset"]["ramp_feedrate_mm_min"]=200
    apply_cutting_result(op,ctx,result,None)
    assert bank["tool_feedEntry"].expression==bank["tool_feedRamp"].expression=="1"


@pytest.mark.parametrize("status,validated,sync",[
    ("estimated",True,True),("estimated",False,False),("estimated",None,False),
    ("estimated",1,False),("preserved",True,False),("unavailable",True,False),
])
def test_ramp_spindle_sync_requires_a_validated_estimated_slotting_reference(status,validated,sync):
    op,ctx,result,bank=fixture(names=["tool_feedRamp","tool_rampSpindleSpeed"])
    bank["tool_rampSpindleSpeed"]._expression="1500 rpm"
    result["preset"]["ramp_feedrate_mm_min"]=225
    result["ramp_feed"]={"status":status,"slotting_reference_validated":validated}
    apply_cutting_result(op,ctx,result,None)
    assert (bank["tool_rampSpindleSpeed"].expression=="tool_spindleSpeed") is sync
    if not sync:assert bank["tool_rampSpindleSpeed"].expression=="1500 rpm"


def adaptive(radial):
    op,ctx,result,bank=fixture(strategy="adaptive2d",doc=axis("command","maximumStepdown"),
                               woc=axis("command","optimalLoad"),
                               names=["maximumStepdown","optimalLoad","loadDeviation","maximumLoad"])
    bank["optimalLoad"]._expression="1 mm";bank["loadDeviation"]._expression="0.1 mm"
    value=result["plan"]["variables"]["woc"];value.update(native_value_mm=.5,modeled_value_mm=.55)
    result["adaptive_engagement"]={"radial_controls":radial,"nominal_woc_mm":.5,
                                    "load_deviation_mm":.05,"modeled_peak_woc_mm":.55}
    return op,ctx,result,bank


def test_adaptive_peak_never_gets_written_as_nominal_optimal_load():
    op,ctx,result,bank=adaptive("optimize")
    apply_cutting_result(op,ctx,result,None)
    assert bank["optimalLoad"].value.value==.05
    assert bank["loadDeviation"].value.value==.005
    assert bank["maximumLoad"].value.value==pytest.approx(.055)


def test_adaptive_peak_readback_mismatch_restores_both_radial_controls():
    op,ctx,result,bank=adaptive("optimize");bank["maximumLoad"].mismatch=True
    before={name:p.expression for name,p in bank.items()}
    with pytest.raises(ValueError,match="operation restored"):
        apply_cutting_result(op,ctx,result,None)
    assert {name:p.expression for name,p in bank.items()}==before


def test_adaptive_preserve_only_checks_width_without_editing_either_control():
    op,ctx,result,bank=adaptive("preserve")
    result["adaptive_engagement"].update(nominal_woc_mm=1,modeled_peak_woc_mm=1.1)
    apply_cutting_result(op,ctx,result,None)
    assert not any(name in {"optimalLoad","loadDeviation"} for name,_ in bank.writes)


def test_inconsistent_optimized_adaptive_plan_is_rejected_before_writes():
    op,ctx,result,bank=adaptive("optimize")
    result["adaptive_engagement"]["modeled_peak_woc_mm"]=.7
    with pytest.raises(ValueError,match="Inconsistent"):
        apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


def test_tapping_writes_rpm_only_and_preserves_cycle_geometry():
    op,ctx,result,bank=fixture(strategy="drill",doc=axis("none"),woc=axis("none"),names=["threadPitch"])
    result["preset"]["tapping"]=True
    result["profile_resolution"]["resolved"]="tapping"
    ctx["operation_context"]["cycle_type"]="tapping"
    apply_cutting_result(op,ctx,result,None)
    assert bank.writes==[("tool_spindleSpeed","4000.0 rpm")]
    assert bank["threadPitch"].expression=="1"


def test_threading_keeps_feature_pitch_but_uses_specialized_radial_pass_plan():
    op,ctx,result,bank=fixture(strategy="thread",doc=axis("none"),woc=axis("none"),
                               names=["threadPitch","doMultiplePasses","numberOfStepovers","stepover"])
    result["preset"].update(radial_passes=3,radial_stepover_mm=.3)
    result["profile_resolution"]["resolved"]="thread_milling"
    apply_cutting_result(op,ctx,result,None)
    assert bank["threadPitch"].expression=="1"
    assert bank["doMultiplePasses"].value.value is True
    assert bank["numberOfStepovers"].value.value==3
    assert bank["stepover"].value.value==.03


def thread_fixture():
    op,ctx,result,bank=fixture(strategy="thread",doc=axis("none"),woc=axis("none"),
                               names=["threadPitch","doMultiplePasses","numberOfStepovers","stepover"])
    result["profile_resolution"]["resolved"]="thread_milling"
    bank["doMultiplePasses"]._expression="true"
    bank["numberOfStepovers"]._expression="4"
    bank["stepover"]._expression="0.1 mm"
    return op,ctx,result,bank


def test_one_pass_thread_result_disables_an_existing_four_pass_mode():
    op,ctx,result,bank=thread_fixture()
    result["preset"].update(radial_passes=1,radial_stepover_mm=.5413)
    apply_cutting_result(op,ctx,result,None)
    assert bank["doMultiplePasses"].value.value is False
    assert bank["numberOfStepovers"].expression=="4"  # Dormant native input.
    assert bank["stepover"].expression=="0.1 mm"
    assert not any(name in {"numberOfStepovers","stepover"} for name,_ in bank.writes)
    assert bank["threadPitch"].expression=="1"


def test_two_heavy_chill_transitions_update_and_disable_the_native_mode_each_time():
    op,ctx,result,bank=thread_fixture()
    # Native path probes establish total traversal count; here we check that
    # consecutive recalculations replace the mode and its controls correctly.
    for percent,count,feed in [(100,1,900),(0,4,300),(100,1,900),(0,4,300),(100,1,900)]:
        result["load_diagnostics"]={"cut_load_percent":percent}
        result["preset"].update(radial_passes=count,radial_stepover_mm=.5413/count,
                                cutting_feedrate_mm_min=feed)
        bank.writes.clear()
        apply_cutting_result(op,ctx,result,None)
        assert bank["doMultiplePasses"].value.value is (count>1)
        assert bank["tool_feedCutting"].value.value==feed
        assert bank["threadPitch"].expression=="1"
        if count>1:
            assert bank["numberOfStepovers"].value.value==4
            assert bank["stepover"].value.value==pytest.approx(.5413/4/10)
        else:
            assert not any(name in {"numberOfStepovers","stepover"} for name,_ in bank.writes)


def test_failed_single_pass_disable_readback_restores_old_multi_pass_mode():
    op,ctx,result,bank=thread_fixture()
    result["preset"]["radial_passes"]=1
    bank["doMultiplePasses"].mismatch=True
    before={name:p.expression for name,p in bank.items()}
    with pytest.raises(ValueError,match="operation restored"):
        apply_cutting_result(op,ctx,result,None)
    assert {name:p.expression for name,p in bank.items()}==before


def test_single_pass_thread_requires_the_real_mode_flag_before_any_write():
    op,ctx,result,bank=thread_fixture();bank.pop("doMultiplePasses")
    result["preset"]["radial_passes"]=1
    with pytest.raises(ValueError,match="missing controls: doMultiplePasses"):
        apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


def test_missing_specialized_pass_count_does_not_silently_keep_old_multi_passes():
    op,ctx,result,bank=thread_fixture()
    with pytest.raises(ValueError,match="radial passes"):
        apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


def test_ordinary_profile_cannot_relabel_a_native_thread_operation():
    op,ctx,result,bank=thread_fixture();result["profile_resolution"]["resolved"]="wall_finishing"
    with pytest.raises(ValueError,match="profile process"):
        apply_cutting_result(op,ctx,result,None)
    assert not bank.writes
    assert bank["doMultiplePasses"].value.value is True


@pytest.mark.parametrize("strategy,cycle",[("drill","drilling"),("drill",None),("drill","reaming"),("contour2d","tapping")])
def test_tap_tool_synchronization_flag_does_not_authorize_a_non_tapping_native_cycle(strategy,cycle):
    op,ctx,result,bank=fixture(strategy=strategy,doc=axis("none"),woc=axis("none"))
    result["profile_resolution"]["resolved"]="tapping";result["preset"]["tapping"]=True
    ctx["operation_context"]["cycle_type"]=cycle;ctx["capabilities"]["synchronized"]=True
    with pytest.raises(ValueError,match="native drilling operation.*tapping cycle"):
        apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


def test_tapping_profile_cannot_fall_through_to_ordinary_feed_writes_when_marker_is_missing():
    op,ctx,result,bank=fixture(strategy="drill",doc=axis("none"),woc=axis("none"))
    result["profile_resolution"]["resolved"]="tapping";ctx["operation_context"]["cycle_type"]="tapping"
    with pytest.raises(ValueError,match="Missing specialized tapping"):
        apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


@pytest.mark.parametrize("strategy",["contour2d","bore","thread_milling","drill"])
def test_thread_profile_cannot_relabel_a_non_thread_native_toolpath(strategy):
    op,ctx,result,bank=fixture(strategy=strategy,doc=axis("none"),woc=axis("none"))
    result["profile_resolution"]["resolved"]="thread_milling"
    with pytest.raises(ValueError,match="current native thread-milling"):
        apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


@pytest.mark.parametrize("strategy,cycle,accepted",[
    ("drill","reaming",True),("drill","boring",False),("drill","reaming-boring",False),
    ("drill","drilling",False),("drill",None,False),("ream","reaming",False),
])
def test_reaming_profile_requires_the_exact_verified_native_cycle(strategy,cycle,accepted):
    op,ctx,result,bank=fixture(strategy=strategy,doc=axis("none"),woc=axis("none"))
    result["profile_resolution"]["resolved"]="reaming";result["preset"]["reaming"]=True
    ctx["operation_context"]["cycle_type"]=cycle
    if accepted:
        apply_cutting_result(op,ctx,result,None)
        assert bank["tool_feedPlunge"].value.value==150
    else:
        with pytest.raises(ValueError,match="native drilling operation.*reaming cycle"):
            apply_cutting_result(op,ctx,result,None)
        assert not bank.writes


def test_source_data_profile_uses_typed_baseline_writer_without_role_geometry():
    op,ctx,result,bank=fixture(names=["maximumStepdown"])
    result["profile_resolution"]["resolved"]="source_data";result.pop("plan")
    result["preset"]["readback"]={"tool_feedCutting":750}
    seen=[]
    def writer(cap,values):seen.append((cap,values));return {"tool_feedCutting":"750 mm/min"}
    apply_cutting_result(op,ctx,result,writer)
    assert seen and bank.writes==[("tool_feedCutting","750 mm/min")]
    assert bank["maximumStepdown"].expression=="1"


def circular_fixture():
    op,ctx,result,bank=fixture(strategy="contour2d")
    ctx["operation_context"].update(roughing_passes=False,path_feed={
        "kind":"internal_circle","validated":True,"contact_diameter_mm":12.7,
        "geometry_fingerprint":"current-selected-circle"})
    result.update(feed_reference="tool_center_xy",result={"feed_mm_min":900},
                  circular_feed={"geometry_fingerprint":"current-selected-circle",
                      "input_reference":"contour","side":"internal",
                      "tool_center_feed_mm_min":450,"contour_feed_mm_min":900})
    result["preset"].update(cutting_feedrate_mm_min=450,
                            lead_in_feedrate_mm_min=270,lead_out_feedrate_mm_min=270)
    return op,ctx,result,bank


def test_typed_selected_circle_writes_the_once_converted_feed_without_another_multiplier():
    op,ctx,result,bank=circular_fixture()
    apply_cutting_result(op,ctx,result,None)
    assert bank["tool_feedCutting"].value.value==450


@pytest.mark.parametrize("change",[
    "missing_conversion","stale_geometry","lost_geometry","wrong_reference",
    "wrong_side","already_center_input","double_command_conversion","double_model_conversion",
])
def test_typed_selected_circle_rejects_stale_or_double_converted_plans_before_writes(change):
    op,ctx,result,bank=circular_fixture()
    if change=="missing_conversion":result.pop("circular_feed")
    elif change=="stale_geometry":ctx["operation_context"]["path_feed"]["geometry_fingerprint"]="changed"
    elif change=="lost_geometry":ctx["operation_context"].pop("path_feed")
    elif change=="wrong_reference":result["feed_reference"]="linear"
    elif change=="wrong_side":result["circular_feed"]["side"]="external"
    elif change=="already_center_input":result["circular_feed"]["input_reference"]="tool_center"
    elif change=="double_command_conversion":result["preset"]["cutting_feedrate_mm_min"]=225
    elif change=="double_model_conversion":result["circular_feed"]["contour_feed_mm_min"]=450
    with pytest.raises(ValueError):apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


def test_source_data_does_not_reinterpret_an_existing_circle_feed():
    op,ctx,result,bank=circular_fixture()
    result["profile_resolution"]["resolved"]="source_data";result.pop("circular_feed")
    result["preset"]["readback"]={"tool_feedCutting":750}
    apply_cutting_result(op,ctx,result,lambda *args:{"tool_feedCutting":"750 mm/min"})
    assert bank.writes==[("tool_feedCutting","750 mm/min")]


def test_older_boring_profile_without_typed_path_metadata_retains_its_existing_contract():
    op,ctx,result,bank=fixture(strategy="bore",doc=axis("helix_pitch","threadPitch"),names=["threadPitch"])
    result.update(feed_reference="tool_center_xy",circular_feed={"input_reference":"contour",
        "side":"internal","tool_center_feed_mm_min":900,"contour_feed_mm_min":1800})
    apply_cutting_result(op,ctx,result,None)
    assert bank["tool_feedCutting"].value.value==900


@pytest.mark.parametrize("missing",["profile_resolution","plan"])
def test_partial_profile_metadata_never_falls_back_to_legacy_geometry_writes(missing):
    op,ctx,result,bank=fixture();result.pop(missing)
    with pytest.raises(ValueError,match="profile"):
        apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


def helical_fixture(strategy="bore",internal=True):
    if strategy=="bore":
        op,ctx,result,bank=fixture(strategy="bore",doc=axis("helix_pitch","threadPitch"),names=["threadPitch"])
        ctx["operation_context"]["path_feed"]={"kind":"internal_circle","validated":True,
            "geometry_fingerprint":"current-bore"}
        pitch=result["plan"]["variables"]["doc"]["native_value_mm"]
    else:
        op,ctx,result,bank=thread_fixture()
        pitch=1.25
        ctx["operation_context"].update(pitch_mm=pitch,internal=internal)
        result["preset"].update(radial_passes=1)
    result.update(feed_reference="tool_center_3d",model_feed_reference="contour_xy",result={"feed_mm_min":900},
        helical_feed={"input_reference":"contour_xy","side":"internal" if internal else "external",
            "contour_xy_feed_mm_min":900,"tool_center_xy_feed_mm_min":450,
            "tool_center_3d_feed_mm_min":475,"axial_pitch_mm_per_orbit":pitch,"within_feed_limit":True})
    if strategy=="bore":result["helical_feed"]["geometry_fingerprint"]="current-bore"
    result["preset"]["cutting_feedrate_mm_min"]=475
    return op,ctx,result,bank


def test_typed_bore_writes_3d_helix_feed_and_its_exact_commanded_pitch():
    op,ctx,result,bank=helical_fixture()
    apply_cutting_result(op,ctx,result,None)
    assert bank["tool_feedCutting"].value.value==475
    assert bank["threadPitch"].value.value==.5


@pytest.mark.parametrize("change",["missing","stale_geometry","lost_geometry","xy_output",
    "xy_input","xy_command","model_feed","pitch","wrong_side","over_limit","invalid_limit","invalid_xy"])
def test_bore_helix_plan_rejects_stale_or_misowned_feed_before_writes(change):
    op,ctx,result,bank=helical_fixture()
    if change=="missing":result.pop("helical_feed")
    elif change=="stale_geometry":ctx["operation_context"]["path_feed"]["geometry_fingerprint"]="changed"
    elif change=="lost_geometry":ctx["operation_context"].pop("path_feed")
    elif change=="xy_output":result["feed_reference"]="tool_center_xy"
    elif change=="xy_input":result["helical_feed"]["input_reference"]="tool_center_xy"
    elif change=="xy_command":result["preset"]["cutting_feedrate_mm_min"]=450
    elif change=="model_feed":result["result"]["feed_mm_min"]=475
    elif change=="pitch":result["plan"]["variables"]["doc"]["native_value_mm"]=2
    elif change=="wrong_side":result["helical_feed"]["side"]="external"
    elif change=="over_limit":result["helical_feed"]["within_feed_limit"]=False
    elif change=="invalid_limit":result["helical_feed"]["within_feed_limit"]=1
    elif change=="invalid_xy":result["helical_feed"]["tool_center_xy_feed_mm_min"]=float("nan")
    with pytest.raises(ValueError):apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


@pytest.mark.parametrize("internal",[True,False])
def test_native_thread_accepts_3d_helix_feed_without_writing_fixed_feature_pitch(internal):
    op,ctx,result,bank=helical_fixture("thread",internal)
    apply_cutting_result(op,ctx,result,None)
    assert bank["tool_feedCutting"].value.value==475
    assert bank["threadPitch"].expression=="1"


@pytest.mark.parametrize("change",["pitch","unknown_side","wrong_side","double_conversion","wrong_model"])
def test_native_thread_helix_rejects_inconsistent_fixed_pitch_or_feed(change):
    op,ctx,result,bank=helical_fixture("thread")
    if change=="pitch":ctx["operation_context"]["pitch_mm"]=1
    elif change=="unknown_side":ctx["operation_context"].pop("internal")
    elif change=="wrong_side":result["helical_feed"]["side"]="external"
    elif change=="double_conversion":result["preset"]["cutting_feedrate_mm_min"]=250
    elif change=="wrong_model":result["result"]["feed_mm_min"]=475
    with pytest.raises(ValueError):apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


def test_optimal_load_descriptor_owns_peak_mapping_for_any_strategy():
    op,ctx,result,bank=adaptive("optimize");op.strategy="multiaxis_roughing"
    apply_cutting_result(op,ctx,result,None)
    assert bank["optimalLoad"].value.value==.05
    assert bank["loadDeviation"].value.value==.005
    assert bank["maximumLoad"].value.value==pytest.approx(.055)


def test_peak_mapping_cannot_be_applied_to_an_ordinary_stepover_descriptor():
    op,ctx,result,bank=adaptive("optimize")
    ctx["capabilities"]["profile_controls"]["woc"]["parameter"]="maximumStepover"
    result["plan"]["variables"]["woc"]["native_parameter"]="maximumStepover"
    with pytest.raises(ValueError,match="optimalLoad"):
        apply_cutting_result(op,ctx,result,None)
    assert not bank.writes


@pytest.mark.parametrize("strategy,resolved,process",[
    ("bore","roughing","milling"),("circular","roughing","milling"),
    ("drill","wall_finishing","milling"),("thread","roughing","milling"),
    ("contour2d","boring","boring"),("contour2d","drilling","drilling"),
])
def test_profile_cannot_reinterpret_native_process_geometry(strategy,resolved,process):
    op,ctx,result,bank=fixture(strategy=strategy)
    result["profile_resolution"]={"resolved":resolved,"profile":{"process":process}}
    with pytest.raises(ValueError):apply_cutting_result(op,ctx,result,None)
    assert not bank.writes
