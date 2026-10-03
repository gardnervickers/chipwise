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

@pytest.mark.parametrize("key,value",[("aggressiveness",float("nan")),("aggressiveness",101),("max_doc_mm",19),("max_woc_mm",7),("max_doc_mm",0),("strategy","bore")])
def test_rejects_unusable_request(key,value):
 r=request();r[key]=value
 with pytest.raises(ValueError):calculate_operation(r)

def test_aggression_changes_budget_without_exceeding_bounds():
 r=request();r["aggressiveness"]=0;a=calculate_operation(r);r["aggressiveness"]=100;b=calculate_operation(r)
 assert b["result"]["chipload_mm"]>=a["result"]["chipload_mm"]
 assert a["machine"]["power_scale"]<b["machine"]["power_scale"]
 assert b["result"]["doc_mm"]<=3 and b["result"]["woc_mm"]<=1.302
