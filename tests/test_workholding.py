from dataclasses import replace
import json

import pytest

from mymill_feeds.engine import evaluate_cut, recommend_cut, NoValidCutError
from mymill_feeds.calculator import calculate
from mymill_feeds.models import CutConstraints, Range, RecommendationRequest
from mymill_feeds.profiles import load_machine_profile, load_material_profile, load_strategy_profile, resolve_tool_by_id


def request():
    return RecommendationRequest(load_machine_profile('mymill'),resolve_tool_by_id('speed_tiger_1_4_3fl'),
        load_material_profile('aluminum'),CutConstraints(Range(.05,6),Range(.05,2),Range(35,80),Range(.02,.06),adaptive=True),
        restarts=0)


def test_normal_default_keeps_numerical_results_and_has_no_new_load_limit():
    r=request()
    implicit=recommend_cut(r)
    explicit=recommend_cut(replace(r,workholding_mode='normal'))
    assert implicit.as_dict() == explicit.as_dict()
    assert implicit.workholding_diagnostics == {'mode':'normal','applied':False}
    assert 'cutting_force' not in implicit.constraint_utilization
    assert 'cutting_force' not in implicit.recommendation_diagnostics['limits']


@pytest.mark.parametrize('mode,fraction',[('gentle',.6),('very_gentle',.35)])
def test_workholding_reduces_load_without_relaxing_chipload_floor_or_raising_motion(mode,fraction):
    r=request()
    normal=recommend_cut(r)
    result=recommend_cut(replace(r,workholding_mode=mode))
    d=result.workholding_diagnostics
    assert result.valid
    assert result.cutting_force_n <= normal.cutting_force_n*fraction
    assert result.deflection_mm <= normal.deflection_mm*fraction
    assert result.rpm <= normal.rpm
    assert result.feed_mm_min <= normal.feed_mm_min
    assert result.chipload_mm >= r.constraints.chipload_mm.minimum
    assert result.surface_speed_m_min >= r.constraints.surface_speed_m_min.minimum
    assert result.mrr_cm3_min > 0
    assert d['force_budget_fraction'] == fraction
    assert d['force_ratio'] <= fraction
    assert d['deflection_ratio'] <= fraction
    assert d['mrr_ratio'] == pytest.approx(result.mrr_cm3_min/normal.mrr_cm3_min)
    assert d['baseline']['doc_mm'] == normal.doc_mm
    assert not d['workholding_capacity_verified']
    assert d['scope'] == 'steady_milling_only'
    assert result.recommendation_diagnostics['limits']['cutting_force']['upper'] == d['max_cutting_force_n']
    json.dumps(result.as_dict(),allow_nan=False)


def test_more_gentle_level_has_lower_force_and_removal_rate():
    r=request()
    normal,gentle,very=[recommend_cut(replace(r,workholding_mode=m)) for m in ('normal','gentle','very_gentle')]
    assert normal.cutting_force_n > gentle.cutting_force_n > very.cutting_force_n
    assert normal.mrr_cm3_min > gentle.mrr_cm3_min > very.mrr_cm3_min


def test_locked_cut_rejects_gentle_instead_of_lowering_chipload():
    r=request()
    r=replace(r,constraints=CutConstraints(Range.fixed(1),Range.fixed(.5),Range.fixed(40),Range.fixed(.02)))
    assert recommend_cut(r).valid
    with pytest.raises(NoValidCutError,match='allow a smaller DOC/WOC'):
        recommend_cut(replace(r,workholding_mode='gentle'))


@pytest.mark.parametrize('family,ballnose',[('drill',False),('spot_drill',False),('ball_endmill',True),('chamfer_mill',False)])
def test_unsupported_geometry_does_not_silently_use_milling_policy(family,ballnose):
    r=request()
    r=replace(r,tool=replace(r.tool,family=family,ballnose=ballnose),workholding_mode='gentle')
    with pytest.raises(NoValidCutError,match='modeled milling only'):
        recommend_cut(r)


def test_force_constraint_is_applied_to_evaluation():
    r=request()
    values=dict(doc_mm=1,woc_mm=.5,surface_speed_m_min=40,chipload_mm=.02)
    normal=evaluate_cut(r,**values)
    limited=replace(r,constraints=replace(r.constraints,max_cutting_force_n=normal.cutting_force_n*.5))
    cut=evaluate_cut(limited,**values)
    assert not cut.valid
    assert 'cutting_force_max' in cut.violations
    assert cut.constraint_utilization['cutting_force'] == pytest.approx(2)


@pytest.mark.parametrize('cap',[0,-1,float('nan'),float('inf'),True])
def test_force_limit_validation(cap):
    r=request()
    with pytest.raises(NoValidCutError,match='max_cutting_force_n'):
        recommend_cut(replace(r,constraints=replace(r.constraints,max_cutting_force_n=cap)))


def test_unknown_mode_is_rejected():
    with pytest.raises(NoValidCutError,match='workholding_mode'):
        recommend_cut(replace(request(),workholding_mode='quiet'))


def test_public_calculate_exposes_selected_mode():
    r=request()
    outcome=calculate(r.machine,r.tool,r.material,load_strategy_profile('adaptive_roughing'),
        doc_mm=r.constraints.doc_mm,woc_mm=r.constraints.woc_mm,
        surface_speed=r.constraints.surface_speed_m_min,chipload=r.constraints.chipload_mm,
        restarts=0,workholding_mode='gentle')
    assert outcome.result.valid
    assert outcome.result.workholding_diagnostics['mode'] == 'gentle'
    assert outcome.request.workholding_mode == 'gentle'


@pytest.mark.parametrize('agent',[False,True])
def test_cli_exposes_workholding_mode(agent,capsys):
    from mymill_feeds.agent_cli import main as agent_main
    from mymill_feeds.cli import main as cli_main
    args=['recommend','--tool-id','speed_tiger_1_4_3fl','--material','aluminum',
        '--doc-min-mm','.05','--doc-max-mm','2','--woc-mm','.5',
        '--surface-speed-min-m-min','40','--surface-speed-max-m-min','40',
        '--chipload-min-mm','.02','--chipload-max-mm','.02',
        '--restarts','0','--workholding-mode','gentle']
    if not agent:args.append('--json')
    assert (agent_main if agent else cli_main)(args) == 0
    payload=json.loads(capsys.readouterr().out)
    result=payload['result'] if agent else payload['recommendation']
    assert result['workholding_diagnostics']['mode'] == 'gentle'
    assert result['workholding_diagnostics']['force_ratio'] <= .6
