import pytest
from fusion_addins.MymillCuttingData.operation_contract import operation_updates
from mymill_feeds.panel_cli import calculate_operation

def request(strategy):
    return {"strategy":strategy,"face_rpm":2000,"face_feed_per_tooth_mm":.0375,"aggressiveness":50,"max_doc_mm":.5 if strategy=="bore" else 3,"max_woc_mm":1.27,"material":"aluminum","machine_profile":"mymill","machine_limits":{},"operation_context":{"hole_diameter_mm":12.7127,"cycle_type":"chip-breaking"},"tool":{"type":"flat end mill","BMC":"carbide","unit":"millimeters","geometry":{"DC":6.35,"NOF":3,"LCF":18,"LB":25}}}

@pytest.mark.parametrize("strategy,depth,width",[("adaptive2d","maximumStepdown","optimalLoad"),("face","maximumStepdown","stepover"),("contour2d","maximumStepdown","maximumStepover"),("bore","threadPitch",None)])
def test_strategy_maps_actual_pass_controls(strategy,depth,width):
    result=calculate_operation(request(strategy));u=operation_updates(strategy,result["preset"])
    assert depth in u
    assert (width in u) if width else "stepover" not in u
    if strategy=="bore":assert "doMultipleDepths" not in u and u["useAngle"]=="false"
    assert not any(n in u for n in ["cycleType","peckingDepth","finishingStepover","numberOfFinishingStepovers"])

def test_drill_uses_explicit_feed_per_revolution_and_leaves_cycle_alone():
    r=request("drill");r.update(drill_rpm=2500,drill_feed_per_rev_mm=.08)
    r["tool"].update(type="drill",BMC="hss");r["tool"]["geometry"]["NOF"]=2
    result=calculate_operation(r);p=result["preset"]
    assert p["spindle_speed_rpm"]==pytest.approx(2500)
    assert .04<=p["feed_per_revolution_mm"]<=.06+1e-9
    assert p["plunge_feedrate_mm_min"]==pytest.approx(p["feed_per_revolution_mm"]*2500)
    assert set(operation_updates("drill",p))=={"tool_spindleSpeed","tool_feedPlunge"}

@pytest.mark.parametrize("cycle",["tapping","reaming","boring"])
def test_drill_rejects_cycles_requiring_different_tool_model(cycle):
    r=request("drill");r["tool"]["type"]="drill";r["operation_context"]["cycle_type"]=cycle
    with pytest.raises(ValueError,match="Supported drill cycles"):calculate_operation(r)

def test_bore_rejects_unmodeled_radial_passes_and_no_clearance():
    r=request("bore");r["operation_context"]["multiple_passes"]=True
    with pytest.raises(ValueError,match="multiple radial"):calculate_operation(r)
    r["operation_context"].update(multiple_passes=False,hole_diameter_mm=6)
    with pytest.raises(ValueError,match="exceed cutter"):calculate_operation(r)

def test_face_mill_honors_explicit_speed_chipload_and_engagement_bounds():
    r=request("face");r.update(max_doc_mm=1,max_woc_mm=25)
    r["tool"].update(type="face mill");r["tool"]["geometry"].update(DC=50,NOF=4,LCF=12,LB=48,RE=.7874)
    result=calculate_operation(r)
    assert result["result"]["valid"] and 0<result["preset"]["doc_mm"]<=1
    assert result["result"]["rpm"]<=2000.00001 and result["result"]["chipload_mm"]<=.0375


def test_bore_feed_conversion_accounts_for_radial_stock_and_has_explicit_reference():
    r=request("bore");r["operation_context"]["radial_stock_mm"]=.15
    result=calculate_operation(r);p=result["preset"]
    assert p["cut_contour_diameter_mm"]==pytest.approx(12.4127)
    assert p["cutting_feedrate_mm_min"]==pytest.approx(result["result"]["feed_mm_min"]*(12.4127-6.35)/12.4127)
    assert result["feed_reference"]=="tool_center_xy"
    r["operation_context"]["compensation_type"]="in control"
    with pytest.raises(ValueError,match="computer compensation"):calculate_operation(r)


@pytest.mark.parametrize("strategy",["face","drill"])
def test_insert_and_drill_baselines_are_required(strategy):
    r=request(strategy);r.pop("face_rpm",None);r.pop("face_feed_per_tooth_mm",None)
    if strategy=="drill":r["tool"]["type"]="drill"
    with pytest.raises(ValueError,match="Starting"):calculate_operation(r)


@pytest.mark.parametrize("strategy",["face","drill"])
def test_explicit_cutting_data_bypasses_panel_generic_defaults(strategy,monkeypatch):
    import mymill_feeds.panel_cli as panel
    def reject_generic(*args,**kwargs):
        raise AssertionError("Explicit cutting data must bypass panel generic defaults")
    monkeypatch.setattr(panel,"resolve_defaults",reject_generic)
    monkeypatch.setattr(panel,"_machine_limited_surface_speed",reject_generic)
    r=request(strategy)
    if strategy=="drill":
        r["tool"].update(type="drill",BMC="hss")
        r["tool"]["geometry"]["NOF"]=2
        r.update(drill_rpm=2500,drill_feed_per_rev_mm=.08)
    assert panel.calculate_operation(r)["result"]["valid"]
