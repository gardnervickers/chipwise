import pytest
from mymill_feeds.panel_cli import calculate_operation

def request():
 return {"strategy":"adaptive2d","aggressiveness":50,"max_doc_mm":3,"max_woc_mm":1.302,"material":"aluminum","machine_profile":"mymill","machine_limits":{},"tool":{"type":"flat end mill","BMC":"carbide","unit":"millimeters","geometry":{"DC":6.35,"NOF":3,"LCF":18,"LB":25}}}

def test_bounds_and_live_machine_caps():
 r=request();r["machine_limits"]={"max_rpm":3000,"max_feed_mm_min":600,"spindle_power_kw":0,"min_rpm":0}
 result=calculate_operation(r);cut=result["result"]
 assert cut["valid"] and cut["rpm"]<=3000.00001 and cut["feed_mm_min"]<=600.00001
 assert cut["doc_mm"]<=3 and cut["woc_mm"]<=1.302
 assert result["machine"]["spindle_power_kw"]==.746

@pytest.mark.parametrize("key,value",[("aggressiveness",float("nan")),("aggressiveness",101),("max_woc_mm",7),("max_doc_mm",0),("strategy","bore")])
def test_rejects_unusable_request(key,value):
 r=request();r[key]=value
 with pytest.raises(ValueError):calculate_operation(r)

def test_maximum_stepdown_above_flutes_is_a_search_ceiling():
 r=request();r['max_doc_mm']=19
 result=calculate_operation(r)
 assert result['result']['valid'] and result['result']['doc_mm']<=18
 assert result['stepdown_limits']['requested_max_mm']==19
 assert result['stepdown_limits']['effective_max_mm']==18

def test_aggression_changes_budget_without_exceeding_bounds():
 r=request();r["aggressiveness"]=0;a=calculate_operation(r);r["aggressiveness"]=100;b=calculate_operation(r)
 assert b["result"]["chipload_mm"]>=a["result"]["chipload_mm"]
 assert a["machine"]["power_scale"]<b["machine"]["power_scale"]
 assert b["result"]["doc_mm"]<=3 and b["result"]["woc_mm"]<=1.302


def test_doc_default_uses_flute_fraction_and_is_not_limited_by_old_strategy_envelope(monkeypatch):
 import mymill_feeds.panel_cli as panel
 original=panel.calculate;bounds=[]
 def capture(*args,**kwargs):
  bounds.append(kwargs['doc_mm'].maximum)
  return original(*args,**kwargs)
 monkeypatch.setattr(panel,'calculate',capture)
 r=request();r.pop('max_doc_mm')
 panel.calculate_operation(r)
 assert bounds[-1]==pytest.approx(14.4)
 r['max_doc_mm']=5
 panel.calculate_operation(r)
 assert bounds[-1]==5


def test_adaptive_woc_default_searches_up_to_quarter_diameter_and_explicit_cap_still_wins(monkeypatch):
 import mymill_feeds.panel_cli as panel
 original=panel.calculate;bounds=[]
 def capture(*args,**kwargs):
  bounds.append(kwargs['woc_mm'].maximum)
  return original(*args,**kwargs)
 monkeypatch.setattr(panel,'calculate',capture)
 r=request();r.pop('max_woc_mm')
 panel.calculate_operation(r)
 # Adaptive clearing searches 5-25% of diameter so a binding limit cannot slot or skim.
 assert bounds[-1]==pytest.approx(.25*6.35)
 r['max_woc_mm']=1.0
 panel.calculate_operation(r)
 assert bounds[-1]==1.0


@pytest.mark.parametrize("strategy", ["adaptive2d", "contour2d"])
def test_user_rpm_cap_constrains_surface_speed_before_optimization(strategy):
 r=request();r["strategy"]=strategy;r["rpm_cap"]=4200
 result=calculate_operation(r)
 assert result["result"]["valid"]
 assert result["result"]["rpm"]<=4200.00001
 assert result["machine"]["max_rpm"]==4250


def indexable_face_request():
 r=request();r.update(strategy='face',max_doc_mm=9.6,max_woc_mm=50,
  facing_limits={'chipload_mm':{'minimum':.04,'maximum':.08},'max_axial_doc_mm':1.5,'source':'Explicit test envelope','basis':'user_assumption'})
 r['tool']={'type':'face mill','BMC':'carbide','unit':'millimeters','geometry':{'DC':50,'NOF':4,'LCF':12,'LB':48}}
 return r

@pytest.mark.parametrize('level',[0,50,100])
def test_indexable_facing_obeys_declared_floor_and_axial_cap(level):
 r=indexable_face_request();r['aggressiveness']=level
 result=calculate_operation(r);cut=result['result'];limits=result['facing_limits']
 assert cut['valid'] and cut['doc_mm']<=1.5
 assert .04-1e-9<=cut['chipload_mm']<=.04+.04*level/100+1e-9
 assert limits['source']=='Explicit test envelope' and limits['insert_load_validated'] is False
 assert limits['original_chipload_mm']=={'minimum':.04,'maximum':.08}


def test_indexable_facing_does_not_infer_missing_limits_from_legacy_feed():
 r=indexable_face_request();r.pop('facing_limits');r['face_feed_per_tooth_mm']=.0375
 with pytest.raises(ValueError,match='Needs facing limits'):calculate_operation(r)
