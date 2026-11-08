import math
import pytest
from mymill_feeds.ramp_feed import adaptive_ramp_feed
from mymill_feeds.panel_cli import calculate_operation


def context(**changes):
    return dict(enabled=True,type="helix",angle_deg=2,
                min_center_diameter_mm=3.175,max_center_diameter_mm=6.0325,
                taper_angle_deg=1,max_stepdown_mm=1,
                source_feed_mm_min=174.725947,feed_reference="tool_center_3d",**changes)


def select(ctx=None, **changes):
    args=dict(context=context() if ctx is None else ctx,operation="adaptive",
              cutter_family="flat_endmill",cutter_diameter_mm=6.35,
              slotting_feed_mm_min=497.312156,axial_feed_ceiling_mm_min=174.725947,
              machine_feed_ceiling_mm_min=5000)
    args.update(changes)
    return adaptive_ramp_feed(**args)


def test_tight_helix_corrects_slotting_reference_and_does_not_force_above_plunge():
    r=select()
    assert r["path_feed_mm_min"]==pytest.approx(497.312156/3)
    assert r["path_feed_mm_min"]<174.725947
    assert r["ramp_angle_deg"]>2
    assert r["axial_feed_mm_min"]==pytest.approx(r["path_feed_mm_min"]*math.sin(math.radians(r["ramp_angle_deg"])))
    assert r["limiting_factors"]==("cutting",)
    assert not r["ramp_capability_confirmed"] and not r["entry_load_validated"]


def test_wide_helix_can_be_faster_than_plunge_without_using_plunge_multiplier():
    c=context();c.update(min_center_diameter_mm=25,max_center_diameter_mm=25,taper_angle_deg=0)
    r=select(c)
    assert r["path_feed_mm_min"]>174.725947
    assert r["path_feed_mm_min"]==pytest.approx(497.312156*25/31.35)


@pytest.mark.parametrize("changes,limiter",[({"machine_feed_ceiling_mm_min":20},"machine"),({"axial_feed_ceiling_mm_min":.1},"axial")])
def test_independent_caps(changes,limiter):
    r=select(**changes)
    assert limiter in r["limiting_factors"]
    assert r["axial_feed_mm_min"]<=changes.get("axial_feed_ceiling_mm_min",174.725947)+1e-10
    assert r["path_feed_mm_min"]<=changes.get("machine_feed_ceiling_mm_min",5000)


@pytest.mark.parametrize("key,value",[("enabled",False),("type","plunge"),("type","smooth profile"),("feed_reference",None),("angle_deg",0),("angle_deg",4),("angle_deg",True),("min_center_diameter_mm",0),("min_center_diameter_mm",7),("max_center_diameter_mm",float("nan")),("taper_angle_deg",None),("taper_angle_deg",-1),("max_stepdown_mm",0)])
def test_unsupported_context_preserves_source(key,value):
    c=context();c[key]=value
    r=select(c)
    assert r["status"]=="preserved" and r["path_feed_mm_min"]==174.725947


@pytest.mark.parametrize("source",[None,0,True,float("inf"),"174"])
def test_missing_source_does_not_invent_fallback(source):
    c=context();c.update(enabled=False,source_feed_mm_min=source)
    r=select(c)
    assert r["status"]=="unavailable" and r["path_feed_mm_min"] is None


def test_stepdown_limits_worst_axial_slope():
    c=context();c["max_stepdown_mm"]=.1
    r=select(c)
    assert r["pitch_ceiling_mm_per_orbit"]==.1
    assert r["ramp_angle_deg"]==pytest.approx(math.degrees(math.atan(.1/(math.pi*3.175))))


@pytest.mark.parametrize("operation",["bore","face","contour2d"])
def test_other_operations_do_not_reinterpret_ramp_field(operation):
    assert select(operation=operation)["status"]=="preserved"


def request(operation="adaptive2d"):
    return dict(strategy=operation,capabilities={"model_profile":"adaptive_roughing"},
                aggressiveness=50,max_doc_mm=3,max_woc_mm=1.302,
                material="aluminum",machine_profile="mymill",machine_limits={},
                operation_context={"ramp":context()},
                tool={"type":"flat end mill","BMC":"carbide","unit":"millimeters",
                      "geometry":{"DC":6.35,"NOF":3,"LCF":18,"LB":25}})


@pytest.mark.parametrize("operation",["adaptive","adaptive2d"])
def test_panel_uses_separate_full_width_reference_at_cutting_rpm(operation):
    data=request(operation)
    out=calculate_operation(data)
    ramp=out["ramp_feed"];preset=out["preset"]
    assert ramp["status"]=="estimated"
    assert preset["ramp_feedrate_mm_min"]==ramp["path_feed_mm_min"]
    assert ramp["slotting_feed_reference_mm_min"]==pytest.approx(out["result"]["rpm"]*3*ramp["slotting_chipload_mm"])
    assert ramp["slotting_reference_load_model"]["valid"]
    assert ramp["slotting_reference_load_model"]["radial_chip_thinning_factor"]==1
    assert ramp["slotting_reference_doc_mm"]==ramp["pitch_ceiling_mm_per_orbit"]
    assert ramp["slotting_reference_woc_mm"]==6.35
    assert preset["plunge_feedrate_mm_min"]==out["result"]["plunge_mm_min"]
    assert ramp["slotting_feed_reference_mm_min"]!=out["result"]["feed_mm_min"]
    data["operation_context"]={}
    omitted=calculate_operation(data)
    assert "ramp_feedrate_mm_min" not in omitted["preset"]
    assert omitted["result"]==out["result"]
    data["operation_context"]={"ramp":{"source_feed_mm_min":222}}
    preserved=calculate_operation(data)
    assert preserved["preset"]["ramp_feedrate_mm_min"]==222
    assert preserved["ramp_feed"]["status"]=="preserved"


def test_failed_slotting_load_reference_preserves_source():
    assert select(slotting_reference_valid=False)["status"]=="preserved"


def test_panel_preserves_source_when_entry_pitch_exceeds_tool_reach():
    data=request()
    data["operation_context"]["ramp"].update(min_center_diameter_mm=200,max_center_diameter_mm=200,max_stepdown_mm=None)
    out=calculate_operation(data)
    assert out["ramp_feed"]["status"]=="preserved"
    assert out["ramp_feed"]["slotting_reference_load_model"] is None
    assert out["preset"]["ramp_feedrate_mm_min"]==174.725947


def test_taper_radial_motion_increases_pitch_bound():
    c=context();c.update(taper_angle_deg=45,max_stepdown_mm=None)
    r=select(c)
    q=math.tan(math.radians(2))
    assert r["pitch_ceiling_mm_per_orbit"]==pytest.approx(math.pi*6.0325*q/math.sqrt(1-q*q))
    c["taper_angle_deg"]=89
    assert select(c)["status"]=="preserved"


def test_ramp_notes_are_in_words_and_only_for_a_real_ramp():
    data=request()
    data["operation_context"]={}
    assert not any("Ramp" in w for w in calculate_operation(data)["warnings"])
    data["operation_context"]={"ramp":{"enabled":True,"type":"profile","source_feed_mm_min":222}}
    notes=[w for w in calculate_operation(data)["warnings"] if w.startswith("Ramp")]
    assert notes==["Ramp feed kept at its current value: only helical entry is modeled."]
    assert not any("_" in w for w in notes)


def test_aluminum_feedback_raises_reference_ceiling_before_load_and_circle_checks():
    out=calculate_operation(request())
    ramp=out["ramp_feed"];model=ramp["slotting_reference_load_model"]
    assert ramp["reference_chipload_policy_scale"]==1.5
    assert ramp["reference_chipload_requested_mm"]==pytest.approx(ramp["reference_chipload_base_mm"]*1.5)
    assert model["valid"] and ramp["reference_chipload_applied_mm"]==model["chipload_mm"]
    assert model["chipload_mm"]<=ramp["reference_chipload_ceiling_mm"]
    assert ramp["selected_chipload_to_base_ratio"]<=1.5+1e-9
    assert ramp["path_feed_mm_min"]<=ramp["slotting_feed_reference_mm_min"]*ramp["circular_feed_factor"]+1e-9
    assert ramp["axial_feed_mm_min"]<=ramp["axial_feed_ceiling_mm_min"]+1e-9
    assert not ramp["entry_load_validated"]


def test_ramp_chip_floor_is_not_raised_with_the_aluminum_policy(monkeypatch):
    from mymill_feeds import panel_cli as panel
    from mymill_feeds.profiles import load_machine_profile,load_material_profile,load_strategy_profile
    from mymill_feeds.recipe_cli import _tool_from_record
    data=request();tool,_=_tool_from_record(data["tool"],index=0,default_tool_material="carbide")
    expected=panel.resolve_defaults(load_machine_profile("mymill"),tool,load_material_profile("aluminum"),load_strategy_profile("slotting"))["chipload"].final_range.minimum
    original=panel.calculate;seen=[]
    def capture(*args,**kwargs):
        if args[3].name=="slotting" and kwargs["woc_mm"].is_fixed:
            seen.append(kwargs["chipload"].minimum)
        return original(*args,**kwargs)
    monkeypatch.setattr(panel,"calculate",capture)
    calculate_operation(data)
    assert seen==[expected]


def test_other_materials_keep_the_reduced_slotting_reference_policy():
    data=request();data["material"]="brass"
    ramp=calculate_operation(data)["ramp_feed"]
    assert ramp["reference_chipload_policy_scale"]==1
    assert ramp["reference_chipload_requested_mm"]==ramp["reference_chipload_base_mm"]
