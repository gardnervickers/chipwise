"""Panel integration with adaptive ramp calculations from Rust."""
import pytest
from mymill_feeds.panel_cli import calculate_operation


def context(**changes):
    return dict(enabled=True,type="helix",angle_deg=2,
                min_center_diameter_mm=3.175,max_center_diameter_mm=6.0325,
                taper_angle_deg=1,max_stepdown_mm=1,
                source_feed_mm_min=174.725947,feed_reference="tool_center_3d",**changes)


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


def test_panel_preserves_source_when_entry_pitch_exceeds_tool_reach():
    data=request()
    data["operation_context"]["ramp"].update(min_center_diameter_mm=200,max_center_diameter_mm=200,max_stepdown_mm=None)
    out=calculate_operation(data)
    assert out["ramp_feed"]["status"]=="preserved"
    assert out["ramp_feed"]["slotting_reference_load_model"] is None
    assert out["preset"]["ramp_feedrate_mm_min"]==174.725947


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
