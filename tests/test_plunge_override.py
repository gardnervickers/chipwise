from types import SimpleNamespace

import pytest

from mymill_feeds.panel_cli import calculate_operation


def request(**changes):
    return {**dict(strategy="contour2d", aggressiveness=50, max_doc_mm=3, max_woc_mm=1,
                material="aluminum", machine_profile="mymill", operation_context={},
                tool={"type":"flat end mill", "BMC":"carbide", "unit":"millimeters",
                      "geometry":{"DC":6.35,"NOF":3,"LCF":18,"LB":25}}), **changes}


def test_empty_override_keeps_the_exact_automatic_calculation():
    data=request()
    assert calculate_operation({**data,"plunge_feed_mm_min":None})==calculate_operation(data)


@pytest.mark.parametrize("strategy", ["contour2d", "adaptive2d"])
def test_override_changes_only_plunge_and_keeps_ramp_and_cutting_model(strategy):
    data=request()
    data["strategy"]=strategy
    data["operation_context"]={"ramp":dict(enabled=True,type="helix",angle_deg=2,
        min_center_diameter_mm=3.175,max_center_diameter_mm=6.0325,
        taper_angle_deg=1,max_stepdown_mm=1,source_feed_mm_min=175,feed_reference="tool_center_3d")}
    automatic=calculate_operation(data)
    selected=calculate_operation({**data,"plunge_feed_mm_min":200})
    assert selected["result"]==automatic["result"]
    assert selected["ramp_feed"]==automatic["ramp_feed"]
    assert selected["preset"]=={**automatic["preset"],"plunge_feedrate_mm_min":200}
    assert selected["plunge_feed"]==dict(source="user_override",feed_mm_min=200,
        automatic_mm_min=automatic["preset"]["plunge_feedrate_mm_min"],entry_load_validated=False)


@pytest.mark.parametrize("value", [0,-1,float("nan"),float("inf"),True])
def test_override_requires_a_finite_positive_feed(value):
    with pytest.raises(ValueError,match="Plunge feed"):
        calculate_operation(request(plunge_feed_mm_min=value))


def test_override_obeys_effective_machine_limit():
    with pytest.raises(ValueError,match="machine feed limit.*100 mm/min"):
        calculate_operation(request(plunge_feed_mm_min=200,machine_limits={"max_feed_mm_min":100}))


@pytest.mark.parametrize("changes", [{"strategy":"drill"},{"strategy":"thread"},{"capabilities":{"mode":"baseline"}}])
def test_override_does_not_reinterpret_drilling_threading_or_baseline(changes):
    data={**request(),**changes,"plunge_feed_mm_min":200}
    with pytest.raises(ValueError,match="modeled milling"):
        calculate_operation(data)


def test_apply_and_readback_use_selected_plunge_without_altering_other_feeds(monkeypatch):
    from fusion_addins.MymillCuttingData import operation_contract as contract
    data=request(plunge_feed_mm_min=200)
    result=calculate_operation(data)
    captured={}
    monkeypatch.setattr(contract,"apply_parameters",lambda params,updates,checks:captured.update(updates=updates,checks=checks))
    operation=SimpleNamespace(strategy="contour2d",parameters=SimpleNamespace(itemByName=lambda name:object()))
    contract.apply_cutting_result(operation,{"capabilities":{},"operation_context":{"roughing_passes":False}},result,None)
    assert captured["updates"]["tool_feedPlunge"]=="200.0 mm/min"
    assert captured["checks"]["tool_feedPlunge"]==200
    assert captured["checks"]["tool_feedCutting"]==result["preset"]["cutting_feedrate_mm_min"]


def test_finishing_auto_uses_final_cutting_feed_without_changing_load_or_ramp_model():
    data=request(operation_context={"roughing_passes":False,"ramp":{"type":"noRamp"}})
    auto=calculate_operation(data)
    axial=calculate_operation({**data,"operation_context":{"roughing_passes":False,"ramp":{"enabled":True,"type":"plunge"}}})
    assert auto["preset"]["plunge_feedrate_mm_min"]==auto["preset"]["cutting_feedrate_mm_min"]
    assert auto["result"]==axial["result"]
    assert auto["preset"].get("ramp_feedrate_mm_min")==axial["preset"].get("ramp_feedrate_mm_min")
    assert auto["plunge_feed"]["source"]=="finishing_positioning"
    assert auto["plunge_feed"]["entry_load_validated"] is False
    assert auto["plunge_feed"]["heuristic_mm_min"]==auto["result"]["plunge_mm_min"]
    selected=calculate_operation({**data,"plunge_feed_mm_min":100})
    assert selected["preset"]["plunge_feedrate_mm_min"]==100
    assert selected["plunge_feed"]["automatic_mm_min"]==auto["preset"]["cutting_feedrate_mm_min"]


@pytest.mark.parametrize("changes",[
    {"calculation_mode":"roughing"},
    {"operation_context":{"roughing_passes":True}},
    {"operation_context":{"ramp":{"enabled":True,"type":"noRamp"}}},
    {"operation_context":{"ramp":{"type":"helix"}}},
    {"operation_context":{"ramp":{"type":"plunge"}}},
    {"strategy":"adaptive2d"},
])
def test_roughing_and_explicit_entry_keep_the_axial_estimate(changes):
    data={**request(),**changes}
    out=calculate_operation(data)
    assert "plunge_feed" not in out
    assert out["preset"]["plunge_feedrate_mm_min"]==out["result"]["plunge_mm_min"]


def baseline_request(**changes):
    def feed(name,value,unit_type=3):
        return dict(name=name,title=name,display_value=value,value=value,unit_type=unit_type,unit="mm/min")
    return {**request(),"strategy":"parallel","capabilities":dict(mode="baseline",supported=True,
        category={"isMillingStrategy":True,"isFinishingStrategy":True},
        feeds=[feed("tool_feedCutting",1000),feed("tool_feedPlunge",30),feed("tool_feedRamp",50)],passes=[]),**changes}


def test_source_based_finishing_uses_bounded_scaled_cutting_feed_and_keeps_ramp():
    out=calculate_operation(baseline_request(machine_limits={"max_feed_mm_min":600}))
    assert out["preset"]["readback"]=={"tool_feedCutting":600,"tool_feedPlunge":600,"tool_feedRamp":37.5}
    assert out["preset"]["parameter_updates"]["tool_feedPlunge"]=="600.0 mm/min"
    assert {p["name"]:p["value"] for p in out["display"]["feeds"]}==out["preset"]["readback"]
    selected=calculate_operation(baseline_request(plunge_feed_mm_min=200))
    assert selected["preset"]["readback"]["tool_feedPlunge"]==200
    assert selected["plunge_feed"]["automatic_mm_min"]==750
    with pytest.raises(ValueError,match="machine feed limit"):
        calculate_operation(baseline_request(plunge_feed_mm_min=601,machine_limits={"max_feed_mm_min":600}))


@pytest.mark.parametrize("change",["not_finishing","not_milling","synchronized","css","per_rev","roughing","ramp"])
def test_source_based_policy_respects_classification_units_and_entry(change):
    data=baseline_request()
    if change=="not_finishing":data["capabilities"]["category"]["isFinishingStrategy"]=False
    if change=="not_milling":data["capabilities"]["category"]["isMillingStrategy"]=False
    if change=="synchronized":data["capabilities"].update(synchronized=True,pitch_mm=1,speed={"name":"tool_spindleSpeed","value":1000})
    if change=="css":data["capabilities"]["css"]=True
    if change=="per_rev":data["capabilities"]["feeds"][1]["unit_type"]=1
    if change=="roughing":data["operation_context"]={"roughing_passes":True}
    if change=="ramp":data["operation_context"]={"ramp":{"enabled":True,"type":"helix"}}
    out=calculate_operation(data)
    assert "plunge_feed" not in out


def test_disabled_ramp_ignores_readable_but_inactive_helix_type():
    out=calculate_operation(request(operation_context={"ramp":{"enabled":False,"type":"helix"}}))
    assert out["preset"]["plunge_feedrate_mm_min"]==out["preset"]["cutting_feedrate_mm_min"]


def test_source_based_zero_plunge_gets_consistent_positioning_write_and_display():
    data=baseline_request()
    data["capabilities"]["feeds"][1]["display_value"]=0
    data["capabilities"]["feeds"][1]["value"]=0
    out=calculate_operation(data)
    assert out["preset"]["readback"]["tool_feedPlunge"]==750
    assert out["preset"]["parameter_updates"]["tool_feedPlunge"]=="750.0 mm/min"
    assert next(p for p in out["display"]["feeds"] if p["name"]=="tool_feedPlunge")["value"]==750
    assert out["plunge_feed"]["heuristic_mm_min"]==0


@pytest.mark.parametrize("flag,value",[("enabled",False),("editable",False),("deprecated",True)])
def test_inactive_source_cutting_control_does_not_enable_entry_policy(flag,value):
    data=baseline_request();data["capabilities"]["feeds"][0][flag]=value
    out=calculate_operation(data)
    assert "plunge_feed" not in out
    with pytest.raises(ValueError,match="editable mm/min"):
        calculate_operation({**data,"plunge_feed_mm_min":100})


@pytest.mark.parametrize("enabled,kind,positioning",[
    (None,None,True),(None,"noRamp",True),(None,"helix",False),(None,"plunge",False),
    (False,None,True),(False,"noRamp",True),(False,"helix",True),(False,"plunge",True),
    (True,None,False),(True,"noRamp",False),(True,"helix",False),(True,"plunge",False),
])
def test_finishing_ramp_activation_truth_table(enabled,kind,positioning):
    out=calculate_operation(request(operation_context={"ramp":{"enabled":enabled,"type":kind}}))
    assert (out.get("plunge_feed",{}).get("source")=="finishing_positioning") is positioning


@pytest.mark.parametrize("override",[None,200])
def test_eligible_finishing_refuses_unusable_zero_cutting_feed_even_with_override(override):
    data=baseline_request(plunge_feed_mm_min=override)
    data["capabilities"]["feeds"][0]["display_value"]=0
    data["capabilities"]["feeds"][0]["value"]=0
    with pytest.raises(ValueError,match="Finishing cutting feed must be finite and positive"):
        calculate_operation(data)
