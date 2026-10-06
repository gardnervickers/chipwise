"""Grid comparisons test search quality, not physical accuracy of the cut model."""
import math
from dataclasses import replace
from itertools import product

import pytest

from mymill_feeds.engine import evaluate_cut, recommend_cut, NoValidCutError
from mymill_feeds.models import CutConstraints, RecommendationRequest, Range
from mymill_feeds.profiles import load_machine_profile, load_material_profile, resolve_tool_by_id


def request():
    return RecommendationRequest(
        machine=load_machine_profile('mymill'),
        tool=resolve_tool_by_id('speed_tiger_1_4_3fl'),
        material=load_material_profile('aluminum'),
        constraints=CutConstraints(doc_mm=Range(.2, 6), woc_mm=Range(.2, 2),
            surface_speed_m_min=Range(35, 80), chipload_mm=Range(.01, .06), adaptive=True),
        restarts=4,
    )


def scenario(kind):
    r=request()
    if kind == 'feed':
        r=replace(r, machine=replace(r.machine, max_feed_mm_min=250))
    elif kind == 'deflection':
        r=replace(r, constraints=replace(r.constraints, max_deflection_mm=.001))
    elif kind == 'slotting':
        r=replace(r, constraints=replace(r.constraints, woc_mm=Range.fixed(r.tool.diameter_mm), adaptive=False))
    elif kind == 'facing':
        r=replace(r, constraints=replace(r.constraints, doc_mm=Range(.1, .5), woc_mm=Range(2, 5), adaptive=False))
    elif kind == 'power':
        r=replace(r, machine=replace(r.machine, spindle_power_kw=.08, power_scale=.5))
    return r


@pytest.mark.parametrize('kind', ['adaptive', 'feed', 'deflection', 'slotting', 'facing', 'power'])
def test_recommendation_matches_or_beats_dense_feasible_grid(kind):
    r=scenario(kind)
    names=('doc_mm', 'woc_mm', 'surface_speed_m_min', 'chipload_mm')
    grids=[]
    for name in names:
        bounds=getattr(r.constraints, name)
        grids.append([bounds.minimum] if bounds.is_fixed else
                     [bounds.minimum + bounds.span * i / 8 for i in range(9)])
    feasible=[]
    for values in product(*grids):
        cut=evaluate_cut(r, **dict(zip(names, values)))
        if cut.valid:
            feasible.append(cut.mrr_cm3_min)
    assert feasible, 'reference scenario must contain feasible cuts'
    result=recommend_cut(r)
    assert result.valid
    assert result.mrr_cm3_min >= max(feasible) * .98


def test_ballnose_narrow_rpm_window_has_deterministic_feasible_seed():
    r=request()
    t=replace(r.tool, ballnose=True)
    depth=.7
    speed=math.pi*2*math.sqrt(depth*(t.diameter_mm-depth))*2000.5/1000
    r=replace(r, tool=t, machine=replace(r.machine, min_rpm=2000, max_rpm=2001),
        constraints=CutConstraints(Range(.1, 3), Range.fixed(.2), Range.fixed(speed), Range.fixed(.01)),
        restarts=0)
    assert evaluate_cut(r, doc_mm=depth, woc_mm=.2, surface_speed_m_min=speed, chipload_mm=.01).valid
    result=recommend_cut(r)
    assert result.valid
    assert result.doc_mm == pytest.approx(depth, abs=.001)


def test_geometry_caps_are_explained_separately_from_requested_bounds():
    r=request()
    r=replace(r, tool=replace(r.tool, flute_length_mm=.5),
        constraints=replace(r.constraints, doc_mm=Range(.1, 100), woc_mm=Range(.2, 100)), restarts=0)
    result=recommend_cut(r)
    assert result.valid and result.doc_mm <= .5 and result.woc_mm <= r.tool.diameter_mm
    limits=result.recommendation_diagnostics['limits']
    assert limits['doc_mm']['upper'] == 100
    assert limits['doc_vs_flute_length']['upper'] == .5


def test_fixed_cut_reports_fixed_inputs_without_claiming_binding_limits():
    r=request()
    r=replace(r, constraints=CutConstraints(Range.fixed(.2), Range.fixed(.2),
        Range.fixed(40), Range.fixed(.01)))
    result=recommend_cut(r)
    d=result.as_dict()['recommendation_diagnostics']
    assert d['optimized_variables'] == []
    assert len(d['fixed_variables']) == 4
    assert d['search_method'] == 'fixed_evaluation'
    assert not d['global_optimality_proven']
    assert d['scope'] == 'steady_cut_only'
    assert d['phase_feed_basis']['plunge'] == 'strategy_scaled_heuristic'
    assert d['phase_feed_basis']['ramp'] == 'not_modeled'
    assert d['limits']['doc_mm']['fixed']
    assert not d['limits']['doc_mm']['near_upper_bound']
    assert not d['limits']['power']['near_upper_bound']
    assert evaluate_cut(r, doc_mm=.2, woc_mm=.2, surface_speed_m_min=40,
                        chipload_mm=.01).recommendation_diagnostics is None


def test_feed_bound_is_reported_with_actual_value_and_units():
    result=recommend_cut(scenario('feed'))
    limit=result.recommendation_diagnostics['limits']['feed']
    assert limit['near_upper_bound']
    assert limit['value'] == result.feed_mm_min
    assert limit['upper'] == 250 and limit['unit'] == 'mm/min'


def test_infeasible_request_does_not_get_success_diagnostics():
    r=request()
    r=replace(r, constraints=replace(r.constraints, doc_mm=Range.fixed(100)), restarts=0)
    with pytest.raises(NoValidCutError) as exc:
        recommend_cut(r)
    assert exc.value.best_attempt.recommendation_diagnostics is None


def test_drill_phase_provenance_uses_feed_per_revolution():
    r=request()
    r=replace(r, tool=resolve_tool_by_id('chicago_latrobe_57723_6mm_drill'),
        constraints=CutConstraints(Range.fixed(1), Range.fixed(6), Range.fixed(40), Range.fixed(.01)))
    result=recommend_cut(r)
    assert result.recommendation_diagnostics['phase_feed_basis']['plunge'] == 'drill_feed_per_revolution'
    assert result.feed_diagnostics.feed_per_tooth_mm is None
