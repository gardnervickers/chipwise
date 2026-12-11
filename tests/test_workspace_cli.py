import pytest
from mymill_feeds.workspace_cli import calculate_batch,catalog


def request():
    return {"strategy":"adaptive2d","aggressiveness":50,"max_doc_mm":3,"max_woc_mm":1.27,"material":"aluminum","machine_profile":"mymill","tool":{"type":"flat end mill","BMC":"carbide","unit":"millimeters","geometry":{"DC":6.35,"NOF":3,"LCF":18,"LB":25}}}


def test_batch_isolates_failed_calculation_and_preserves_revision():
    bad=request();bad.update(max_doc_mm=100,min_doc_mm=100)
    result=calculate_batch([{"id":"bad","fingerprint":"a","revision":"v1","request":bad},{"id":"good","fingerprint":"b","revision":"v2","request":request()}])
    assert not result[0]["payload"]["ok"] and result[1]["payload"]["ok"]
    assert result[1]["revision"]=="v2"


def test_batch_machine_overrides_do_not_expand_setup_limits():
    r=request();r["machine_limits"]={"max_rpm":2200,"max_feed_mm_min":500};r["machine_overrides"]={"max_rpm":4000,"max_feed_mm_min":2000}
    result=calculate_batch([{"id":"a","fingerprint":"f","request":r}])[0]["payload"]
    assert result["result"]["rpm"]<=2200.00001 and result["result"]["feed_mm_min"]<=500.00001
    r["machine_overrides"]={"max_rpm":float("nan")}
    assert not calculate_batch([{"id":"a","fingerprint":"f","request":r}])[0]["payload"]["ok"]


def test_profile_catalog_uses_installed_profiles():
    c=catalog();assert any(m["id"]=="mymill" for m in c["machines"])
    assert any(m["id"]=="aluminum" for m in c["materials"])


def test_machine_configuration_save_roundtrip_and_rejection(tmp_path,monkeypatch):
    from dataclasses import asdict
    from mymill_feeds.workspace_cli import save_machine,MACHINE_FIELDS
    from mymill_feeds.profiles import load_machine_profile
    monkeypatch.setenv("FUSION_CAM_CONFIG_ROOT",str(tmp_path))
    old=asdict(load_machine_profile("pm728vt"))
    values={key:old[key] for key in MACHINE_FIELDS};values["max_rpm"]=old["max_rpm"]-100
    result=save_machine("pm728vt",values,old)
    assert result["ok"] and load_machine_profile("pm728vt").max_rpm==values["max_rpm"]
    with pytest.raises(ValueError,match="changed"):save_machine("pm728vt",values,old)
    current=asdict(load_machine_profile("pm728vt"))
    for bad in [dict(values,max_rpm=float('nan')),dict(values,min_rpm=values['max_rpm']+1)]:
        with pytest.raises(ValueError):save_machine("pm728vt",bad,current)
        assert asdict(load_machine_profile("pm728vt"))==current
