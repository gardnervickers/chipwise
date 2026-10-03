import copy,json
from pathlib import Path
import pytest
from fusion_addins.MymillCuttingData.capabilities import discover,baseline_updates
from mymill_feeds.panel_cli import calculate_operation
ROWS=json.loads((Path(__file__).parent/"fixtures/fusion_capability_survey.json").read_text())
TOOL={"type":"flat end mill","BMC":"carbide","unit":"millimeters","geometry":{"DC":6.35,"NOF":3,"LCF":18,"LB":25}}

def request(row):
 c=discover(row["name"],row["category"],row["parameters"],TOOL)
 return {"strategy":row["name"],"capabilities":c,"aggressiveness":50,"machine_profile":"mymill","machine_limits":{},"pass_values":{p["name"]:p["display_value"]*.9 for p in c["passes"]}}

@pytest.mark.parametrize("row",ROWS,ids=lambda r:r["name"])
def test_every_installed_schema_discovers_and_applies_only_active_typed_controls(row):
 r=request(row);c=r["capabilities"]
 if not c["supported"]:
  with pytest.raises(ValueError):calculate_operation(r)
  return
 result=calculate_operation(r);p=result["preset"];u=baseline_updates(c,p)
 assert u and set(u)==set(p["readback"])
 for name in u:
  control=next(p for p in row["parameters"] if p["name"]==name)
  assert control["enabled"] and control["editable"] and not control["deprecated"]
  assert control["unit_type"] in (1,3,4)
 assert not any("pitch" in name.lower() or "cusp" in name.lower() for name in u)


def test_future_strategy_and_localized_titles_require_no_strategy_registration():
 row=copy.deepcopy(next(r for r in ROWS if r["name"]=="parallel"));row["name"]="future_finishing_2040"
 for p in row["parameters"]:p["title"]="Localized label"
 result=calculate_operation(request(row))
 assert result["mode"]=="baseline" and "stepover" in result["preset"]["parameter_updates"]


def test_angular_stepover_and_inactive_pass_modes_are_preserved():
 row=next(r for r in ROWS if r["name"]=="rotary_finishing");c=request(row)["capabilities"]
 assert "angularStepover" not in {p["name"] for p in c["passes"]}
 assert all(p["unit_type"]==1 and p["enabled"] for p in c["passes"])


def test_synchronized_turning_preserves_pitch_and_bounds_equivalent_feed():
 row=next(r for r in ROWS if r["name"]=="turning_thread");r=request(row);r["machine_limits"]={"max_rpm":450,"max_feed_mm_min":300}
 p=calculate_operation(r)["preset"]
 assert p["readback"]["tool_spindleSpeed"]*r["capabilities"]["pitch_mm"]<=300
 assert "threadPitch" not in p["parameter_updates"]


def test_pass_increase_rejected_without_load_model():
 row=next(r for r in ROWS if r["name"]=="parallel");r=request(row);r["pass_values"]["stepover"]*=2
 with pytest.raises(ValueError,match="reduced"):calculate_operation(r)


def test_css_speed_mode_preserved_with_machine_rpm_cap():
 row=copy.deepcopy(next(r for r in ROWS if r["name"]=="turning_profile"))
 for p in row["parameters"]:
  if p["name"]=="tool_useConstantSurfaceSpeed":p["value"]=True
  if p["name"]=="tool_spindleSpeed":p.update(enabled=False,editable=False)
  if p["name"]=="tool_maximumSpindleSpeed":p.update(enabled=True,editable=True,value=6000)
 r=request(row);result=calculate_operation(r)
 assert "tool_spindleSpeed" not in result["preset"]["parameter_updates"]
 assert result["preset"]["readback"]["tool_maximumSpindleSpeed"]<=4250
 assert "tool_surfaceSpeed" not in result["preset"]["parameter_updates"]


def test_new_roughing_strategy_reuses_load_model_by_parameter_contract():
 row=copy.deepcopy(next(r for r in ROWS if r["name"]=="adaptive"));row["name"]="new_roughing_strategy"
 r=request(row);r.update(tool=TOOL,material="aluminum",max_doc_mm=3,max_woc_mm=1.27)
 r["capabilities"]["mode"]="model"
 assert r["capabilities"]["model_profile"]=="adaptive_roughing"
 result=calculate_operation(r)
 from fusion_addins.MymillCuttingData.operation_contract import operation_updates
 u=operation_updates(row["name"],result["preset"],r["capabilities"])
 assert "maximumStepdown" in u and "optimalLoad" in u
 assert result["result"]["doc_mm"]<=3.00000001 and result["result"]["woc_mm"]<=1.27000001


def test_editable_tapping_feed_tracks_rpm_times_pitch():
 row=copy.deepcopy(next(r for r in ROWS if r["name"]=="drill"))
 for p in row["parameters"]:
  if p["name"]=="cycleType":p["value"]="tapping"
  if p["name"]=="pitch":p.update(value=.125,enabled=True,editable=True)
 r=request(row);r["machine_limits"]={"max_feed_mm_min":700};result=calculate_operation(r);p=result["preset"]
 assert r["capabilities"]["synchronized"]
 assert p["readback"]["tool_feedPlunge"]==pytest.approx(p["readback"]["tool_spindleSpeed"]*1.25)
 assert "pitch" not in p["parameter_updates"]


def test_live_minimum_speed_and_zero_entry_feed():
 row=copy.deepcopy(next(r for r in ROWS if r["name"]=="parallel"))
 for p in row["parameters"]:
  if p["name"]=="tool_feedEntry":p["value"]=0
 r=request(row);result=calculate_operation(r)
 assert "tool_feedEntry" not in result["preset"]["parameter_updates"]
 r["machine_limits"]={"min_rpm":6000}
 with pytest.raises(ValueError,match="overlap"):calculate_operation(r)
