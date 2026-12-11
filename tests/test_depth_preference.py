from types import SimpleNamespace

import pytest

from mymill_feeds.models import Range
from mymill_feeds import panel_cli as panel


def request(**changes):
    return {"strategy":"contour2d","material":"aluminum","machine_profile":"mymill",
            "aggressiveness":50,"operation_context":{"roughing_passes":False},
            "tool":{"type":"flat end mill","BMC":"carbide","unit":"millimeters",
                    "geometry":{"DC":6.35,"NOF":3,"LCF":26,"LB":28}},**changes}


def test_finish_allowance_and_full_flute_default_are_explicit_assumptions():
    out=panel.calculate_operation(request())
    assert out["result"]["valid"]
    assert out["result"]["woc_mm"]==.25
    assert out["depth_preference"]["target_mm"]==26
    assert out["result"]["doc_mm"]>10
    assert any("incoming radial finish stock" in w for w in out["warnings"])


def test_explicit_finish_bounds_survive_the_new_preferences():
    out=panel.calculate_operation(request(max_doc_mm=3,max_woc_mm=.1,min_doc_mm=3))
    assert out["preset"]["doc_mm"]==3
    assert out["preset"]["woc_mm"]==.1
    assert out["depth_preference"]["selected_source"]=="maximum_depth"


def test_depth_search_does_not_assume_monotonic_feasibility_or_lose_old_found_cut(monkeypatch):
    calls=[]
    def solver(*args,doc_mm,**kwargs):
        calls.append(doc_mm)
        # The old MRR search found 3 mm. Deeper tested islands are nonmonotonic.
        depth=3 if not doc_mm.is_fixed else doc_mm.maximum
        valid=not doc_mm.is_fixed or 8<depth<9
        return SimpleNamespace(result=SimpleNamespace(doc_mm=depth) if valid else None)
    monkeypatch.setattr(panel,"calculate",solver)
    out,info=panel.calculate_depth_preferred(doc_mm=Range(2,10))
    assert 8<out.result.doc_mm<9
    assert info["selected_source"]=="shallower_fixed_trial"
    assert not info["global_optimality_proven"]
    assert calls[0]==Range.fixed(10)
    assert all(2<=d.minimum<=d.maximum<=10 for d in calls)


def test_no_fixed_trial_can_discard_the_valid_variable_depth_baseline(monkeypatch):
    def solver(*args,doc_mm,**kwargs):
        return SimpleNamespace(result=None if doc_mm.is_fixed else SimpleNamespace(doc_mm=7))
    monkeypatch.setattr(panel,"calculate",solver)
    out,info=panel.calculate_depth_preferred(doc_mm=Range(2,10))
    assert out.result.doc_mm==7
    assert info["selected_source"]=="mrr_fallback"


def test_adaptive_depth_targets_cap_but_keeps_nominal_and_peak_distinct():
    data=request(strategy="adaptive2d",max_doc_mm=13,max_woc_mm=6.35,
                 operation_engagement={"doc_mm":6,"woc_mm":1},
                 operation_context={"cut_depth_mm":18,"maximum_load_mm":1.1})
    out=panel.calculate_operation(data)
    assert out["depth_preference"]["target_mm"]==13
    assert out["result"]["doc_mm"]>=6
    assert out["result"]["woc_mm"]==1.1
    assert out["adaptive_engagement"]=={"radial_controls":"preserve","nominal_woc_mm":1,"modeled_peak_woc_mm":1.1}
    with pytest.raises(ValueError,match="peak engagement.*Max WOC"):
        panel.calculate_operation({**data,"max_woc_mm":1})


def test_adaptive_ui_cap_below_existing_depth_is_still_honored():
    out=panel.calculate_operation(request(strategy="adaptive2d",max_doc_mm=3,max_woc_mm=2,
        operation_engagement={"doc_mm":6,"woc_mm":1},operation_context={"maximum_load_mm":1.1}))
    assert out["preset"]["doc_mm"]==3
    assert out["depth_preference"]["target_mm"]==3


def test_failed_preference_does_not_swallow_solver_protocol_or_input_errors(monkeypatch):
    def broken(*args,**kwargs):raise RuntimeError("native protocol error")
    monkeypatch.setattr(panel,"calculate",broken)
    with pytest.raises(RuntimeError,match="native protocol"):
        panel.calculate_depth_preferred(doc_mm=Range(2,10))


@pytest.mark.parametrize("peak",[None,0,-1,.9,True,float('nan'),float('inf'),'1.1'])
def test_adaptive_radial_preservation_requires_known_consistent_peak(peak):
    data=request(strategy="adaptive2d",max_doc_mm=6,max_woc_mm=2,
                 operation_engagement={"doc_mm":3,"woc_mm":1},operation_context={"maximum_load_mm":peak})
    with pytest.raises(ValueError,match="maximumLoad peak.*optimalLoad"):
        panel.calculate_operation(data)


@pytest.mark.parametrize('strategy',['adaptive','adaptive2d'])
def test_variable_radial_adaptive_without_preserved_plan_keeps_existing_objective(strategy):
    out=panel.calculate_operation(request(strategy=strategy,max_doc_mm=3,max_woc_mm=1,capabilities={'model_profile':'adaptive_roughing'}))
    assert 'depth_preference' not in out
    assert 'adaptive_engagement' not in out


def test_strict_adaptive_profile_does_not_opt_into_radial_preservation_or_depth_trials(monkeypatch):
    from dataclasses import replace
    original=panel.load_strategy_profile
    def strict(name):
        profile=original(name)
        return replace(profile,deflection_policy='limit') if name=='adaptive_roughing' else profile
    monkeypatch.setattr(panel,'load_strategy_profile',strict)
    out=panel.calculate_operation(request(strategy='adaptive2d',max_doc_mm=3,max_woc_mm=1,
        operation_engagement={'doc_mm':1,'woc_mm':.5},operation_context={'maximum_load_mm':.55}))
    assert 'depth_preference' not in out
    assert 'adaptive_engagement' not in out
