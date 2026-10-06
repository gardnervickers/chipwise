import pytest
from fusion_addins.MymillCuttingData.operation_contract import operation_updates
from mymill_feeds.panel_cli import calculate_operation

def request(strategy):
    return {"strategy":strategy,"surface_speed_m_min":{"minimum":50,"maximum":100},"face_feed_per_tooth_mm":.0375,"aggressiveness":50,"max_doc_mm":.5 if strategy=="bore" else 3,"max_woc_mm":1.27,"material":"aluminum","machine_profile":"mymill","machine_limits":{},"operation_context":{"hole_diameter_mm":12.7127,"cycle_type":"chip-breaking"},"tool":{"type":"flat end mill","BMC":"carbide","unit":"millimeters","geometry":{"DC":6.35,"NOF":3,"LCF":18,"LB":25}}}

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
    assert p["spindle_speed_rpm"]>2500
    assert .04<=p["feed_per_revolution_mm"]<=.06+1e-9
    assert p["plunge_feedrate_mm_min"]==pytest.approx(p["feed_per_revolution_mm"]*p["spindle_speed_rpm"])
    assert set(operation_updates("drill",p))=={"tool_spindleSpeed","tool_feedPlunge"}

@pytest.mark.parametrize("cycle",["tapping","reaming","boring"])
def test_drill_rejects_cycles_requiring_different_tool_model(cycle):
    r=request("drill");r["tool"]["type"]="drill";r["operation_context"]["cycle_type"]=cycle
    with pytest.raises(ValueError,match="tap tool" if cycle=="tapping" else "Supported drill cycles"):calculate_operation(r)

def test_bore_rejects_unmodeled_radial_passes_and_no_clearance():
    r=request("bore");r["operation_context"]["multiple_passes"]=True
    with pytest.raises(ValueError,match="multiple radial"):calculate_operation(r)
    r["operation_context"].update(multiple_passes=False,hole_diameter_mm=6)
    with pytest.raises(ValueError,match="exceed cutter"):calculate_operation(r)

def test_face_mill_honors_explicit_speed_chipload_and_engagement_bounds():
    r=request("face");r.update(max_doc_mm=1,max_woc_mm=25,surface_speed_m_min={"minimum":200,"maximum":300},rpm_cap=2000)
    r["tool"].update(type="face mill");r["tool"]["geometry"].update(DC=50,NOF=4,LCF=12,LB=48,RE=.7874)
    r["facing_limits"]={"chipload_mm":{"minimum":.01875,"maximum":.0375},"max_axial_doc_mm":1,"source":"Test cutter limits","basis":"user_assumption"}
    result=calculate_operation(r)
    assert result["result"]["valid"] and 0<result["preset"]["doc_mm"]<=1
    assert result["result"]["rpm"]<=2000.00001 and result["result"]["chipload_mm"]<=.0375
    assert 200<=result["result"]["surface_speed_m_min"]<=300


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
    r=request(strategy);r.pop("surface_speed_m_min",None);r.pop("face_feed_per_tooth_mm",None)
    if strategy=="drill":r["tool"]["type"]="drill"
    with pytest.raises(ValueError,match="Maximum|automatic RPM needs"):calculate_operation(r)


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


@pytest.mark.parametrize("strategy",["face","drill"])
def test_previous_operation_rpm_does_not_control_automatic_speed(strategy):
    r=request(strategy)
    if strategy=="drill":
        r["tool"].update(type="drill",BMC="hss")
        r["tool"]["geometry"]["NOF"]=2
        r["drill_feed_per_rev_mm"]=.08
    r["face_rpm"]=r["drill_rpm"]=100
    low=calculate_operation(r)
    r["face_rpm"]=r["drill_rpm"]=4000
    high=calculate_operation(r)
    assert low["result"]["rpm"]==pytest.approx(high["result"]["rpm"])
    assert high["result"]["rpm"]>100
    assert high["speed_resolution"]["source"]=="explicit"
    r["rpm_cap"]=3000
    capped=calculate_operation(r)
    assert capped["result"]["rpm"]<=3000.00001
    assert capped["speed_resolution"]["rpm_cap"]==3000


@pytest.mark.parametrize("strategy",["face","drill"])
def test_automatic_defaults_need_no_manual_speed_and_ignore_old_rpm(strategy):
    r=request(strategy);r.pop("surface_speed_m_min")
    if strategy=="drill":
        r["tool"].update(type="drill",BMC="hss")
        r["tool"]["geometry"]["NOF"]=2
        r["drill_feed_per_rev_mm"]=.08
    r["face_rpm"]=r["drill_rpm"]=500
    first=calculate_operation(r)
    r["face_rpm"]=r["drill_rpm"]=3000
    second=calculate_operation(r)
    assert first["result"]["valid"]
    assert first["result"]["rpm"]==pytest.approx(second["result"]["rpm"])
    assert first["speed_resolution"]["source"]!="explicit"
    assert first["preset"]["spindle_speed_rpm"]>500


@pytest.mark.parametrize("strategy",["adaptive2d","contour2d","bore"])
def test_milling_honors_explicit_cutting_speed_bounds(strategy):
    r=request(strategy);r["surface_speed_m_min"]={"minimum":40,"maximum":60}
    result=calculate_operation(r)
    assert 40<=result["result"]["surface_speed_m_min"]<=60


def test_explicit_milling_speed_outside_machine_limits_fails():
    r=request("adaptive2d");r["surface_speed_m_min"]={"minimum":200,"maximum":300}
    with pytest.raises(ValueError):calculate_operation(r)


def test_drill_hole_depth_derates_automatic_speed_and_feed():
    r=request("drill");r.pop("surface_speed_m_min")
    r["tool"].update(type="drill",BMC="hss");r["tool"]["geometry"]["NOF"]=2
    r["drill_feed_per_rev_mm"]=.08
    shallow=calculate_operation(r)
    deep=calculate_operation({**r,"hole_depth_mm":6.35*5})
    assert deep["result"]["rpm"]==pytest.approx(shallow["result"]["rpm"]*.7,rel=1e-6)
    assert deep["preset"]["feed_per_revolution_mm"]<=shallow["preset"]["feed_per_revolution_mm"]*.8+1e-12
    assert any("5.0xD" in w for w in deep["warnings"])
    assert not any("xD" in w for w in shallow["warnings"])


def test_tapping_baseline_reports_tap_table_reference_without_new_writes():
    from fusion_addins.MymillCuttingData.capabilities import discover
    import json
    from pathlib import Path
    rows=json.loads((Path(__file__).parent/"fixtures/fusion_capability_survey.json").read_text())
    row=json.loads(json.dumps(next(x for x in rows if x["name"]=="drill")))
    for p in row["parameters"]:
        if p["name"]=="cycleType":p["value"]="tapping"
        if p["name"]=="pitch":p["enabled"]=True
    tool={"type":"tap right hand","unit":"millimeters","geometry":{"DC":6,"NOF":3}}
    caps=discover("drill",row["category"],row["parameters"],tool)
    assert caps["synchronized"]
    result=calculate_operation({"strategy":"drill","capabilities":caps,"aggressiveness":50,"machine_profile":"mymill",
                                "machine_limits":{},"pass_values":{},"material":"aluminum","tool":tool})
    assert any(w.startswith("Tap speed table reference") for w in result["warnings"])


TAP = {"type": "tap right hand", "unit": "inches", "BMC": "hss", "geometry": {"DC": 0.086, "TP": 0.0178571, "NOF": 2}}
THREAD_MILL = {"type": "thread mill", "unit": "inches", "BMC": "carbide",
               "geometry": {"DC": 0.29, "NOF": 3, "LCF": 0.0625, "LB": 2.0, "SFDM": 0.3125, "shoulder-length": 0.75, "TP": 0.0625}}


def test_tapping_calculates_rpm_only_and_writes_spindle_speed():
    request = {"strategy": "drill", "aggressiveness": 0, "material": "aluminum", "machine_profile": "pm728vt",
               "machine_limits": {"max_rpm": 1500}, "operation_context": {"cycle_type": "tapping"},
               "capabilities": {"mode": "model"}, "tool": TAP}
    out = calculate_operation(request)
    preset = out["preset"]
    assert preset["tapping"] and preset["spindle_speed_rpm"] <= 1500
    assert preset["cutting_feedrate_mm_min"] == pytest.approx(preset["spindle_speed_rpm"] * 0.0178571 * 25.4)
    assert operation_updates("drill", preset) == {"tool_spindleSpeed": f"{preset['spindle_speed_rpm']} rpm"}


def test_thread_milling_writes_center_feed_and_passes_only_when_needed():
    request = {"strategy": "thread", "aggressiveness": 50, "material": "aluminum", "machine_profile": "pm728vt",
               "machine_limits": {}, "capabilities": {"mode": "model"}, "tool": THREAD_MILL,
               "operation_context": {"compensation_type": "computer", "pitch_mm": 1.5875, "internal": True, "major_diameter_mm": 15.72}}
    out = calculate_operation(request)
    preset = out["preset"]
    assert out["feed_reference"] == "tool_center_xy" and preset["radial_passes"] >= 1
    updates = operation_updates("thread", preset)
    assert updates["tool_feedCutting"] == f"{preset['cutting_feedrate_mm_min']} mm/min"
    assert ("numberOfStepovers" in updates) == (preset["radial_passes"] > 1)
    assert "tool_feedPlunge" not in updates
    multi = operation_updates("thread", {**preset, "radial_passes": 3, "radial_stepover_mm": 0.3})
    assert (multi["doMultiplePasses"], multi["numberOfStepovers"], multi["stepover"]) == ("true", "3", "0.3 mm")


def test_thread_without_thread_mill_or_with_cam_compensation_is_rejected():
    base = {"strategy": "thread", "aggressiveness": 50, "material": "aluminum", "machine_profile": "pm728vt", "machine_limits": {},
            "capabilities": {"mode": "model"}, "operation_context": {"compensation_type": "computer", "pitch_mm": 1.5, "major_diameter_mm": 12}}
    with pytest.raises(ValueError, match="thread mill"):
        calculate_operation({**base, "tool": {**THREAD_MILL, "type": "flat end mill"}})
    with pytest.raises(ValueError, match="compensation"):
        calculate_operation({**base, "tool": THREAD_MILL, "operation_context": {**base["operation_context"], "compensation_type": "wear"}})
