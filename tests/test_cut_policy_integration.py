from types import SimpleNamespace

import pytest

from mymill_feeds.panel_cli import calculate_operation
from fusion_addins.MymillCuttingData.operation_contract import apply_cutting_result


def contour(**changes):
    return {"strategy":"contour2d","material":"aluminum","machine_profile":"mymill",
            "aggressiveness":50,"max_doc_mm":20,"max_woc_mm":.25,
            "operation_context":{"roughing_passes":False},
            "tool":{"type":"flat end mill","BMC":"carbide","unit":"millimeters",
                    "geometry":{"DC":6.35,"NOF":3,"LCF":26,"LB":20}},**changes}


def circle(diameter=12.7127):
    return {"status":"circular","side":"internal","controlling_diameter_mm":diameter,
            "fingerprint":"selected-circle-fixture"}


def face(**changes):
    return {"strategy":"face","material":"aluminum","machine_profile":"mymill",
            "aggressiveness":50,"max_doc_mm":2,"max_woc_mm":50,
            "facing_limits":{"chipload_mm":{"minimum":.1,"maximum":.125},
                             "max_axial_doc_mm":2,"source":"Fixture declared insert limits","basis":"user_assumption"},
            "operation_context":{"facing":{"cut_depth_mm":2,"raster":{
                "stroke_length_mm":190.02,"crossfeed_span_mm":105,"link_length_mm":0}}},
            "tool":{"type":"face mill","BMC":"carbide","unit":"millimeters",
                    "geometry":{"DC":50,"NOF":4,"LCF":12,"LB":48,"RE":.7874,"TA":11}},**changes}


def test_facing_compares_pass_cost_instead_of_only_peak_mrr():
    result=calculate_operation(face())
    selected=result['facing_selection']
    assert result['result']['valid']
    assert result['preset']['doc_mm']==2
    assert result['preset']['woc_mm']<10
    assert selected['estimated_time_s']<selected['baseline_estimated_time_s']
    assert result['result']['chipload_mm']>=.1
    assert not selected['global_optimality_proven']
    assert not selected['entry_engagement_verified']


def test_facing_hard_ceiling_and_floor_survive_pass_preferences():
    result=calculate_operation(face(max_doc_mm=.5,min_doc_mm=.5))
    assert result['preset']['doc_mm']==.5
    assert result['result']['valid']
    with pytest.raises(ValueError,match='Minimum stepdown'):
        calculate_operation(face(max_doc_mm=.5,min_doc_mm=1))


def test_internal_finish_models_curvature_and_converts_final_feed_once():
    result=calculate_operation(contour(operation_context={'roughing_passes':False,'contour_geometry':circle()}))
    planned=result['circular_feed'];factor=(12.7127-6.35)/12.7127
    assert result['result']['valid']
    assert result['result']['woc_mm']>.25
    assert result['preset']['woc_mm']==.25
    assert result['preset']['cutting_feedrate_mm_min']==pytest.approx(result['result']['feed_mm_min']*factor)
    assert result['preset']['plunge_feedrate_mm_min']==result['preset']['cutting_feedrate_mm_min']
    assert planned['contour_feed_mm_min']==result['result']['feed_mm_min']
    assert planned['load_and_mrr_are_conservative_estimates']
    assert result['feed_reference']=='tool_center_xy'


def test_unresolved_circle_never_becomes_an_uncorrected_ready_result():
    with pytest.raises(ValueError,match='geometry is unresolved'):
        calculate_operation(contour(operation_context={'roughing_passes':False,
            'contour_geometry':{'status':'unresolved','reason':'unknown_chain_side'}}))


def adaptive(nominal=3.543122,peak=3.8974342,depth=10.26014,**changes):
    return contour(strategy='adaptive2d',max_woc_mm=6.35,adaptive_radial_policy='depth_first',
                   operation_engagement={'doc_mm':depth,'woc_mm':nominal},
                   operation_context={'maximum_load_mm':peak},**changes)


def test_adaptive_can_reach_deeper_depth_by_reducing_radial_engagement():
    result=calculate_operation(adaptive())
    plan=result['adaptive_engagement']
    assert result['result']['valid']
    assert result['preset']['doc_mm']==20
    assert plan['radial_controls']=='optimize'
    assert plan['nominal_woc_mm']<=6.35*.25
    assert plan['modeled_peak_woc_mm']<3.8974342
    assert plan['nominal_woc_mm']+plan['load_deviation_mm']==pytest.approx(result['result']['woc_mm'])
    assert plan['load_deviation_mm']/plan['nominal_woc_mm']==pytest.approx(.1)


class Parameter:
    def __init__(self,bank,name,expression='1'):
        self.bank,self.name,self.expression=bank,name,expression
    @property
    def value(self):
        if self.name=='maximumLoad':
            number=self.bank['optimalLoad'].value.value+self.bank['loadDeviation'].value.value
            if self.bank.get('_mismatch'):number*=1.2
        elif self.expression in self.bank:number=self.bank[self.expression].value.value
        elif self.expression=='tool_feedCutting * 0.6':number=self.bank['tool_feedCutting'].value.value*.6
        elif self.expression in ['true','false']:number=self.expression=='true'
        elif self.expression=='optimalLoad * 0.1':number=self.bank['optimalLoad'].value.value*.1
        else:
            number=float(self.expression.split()[0])
            if self.name in ['optimalLoad','loadDeviation','maximumStepdown']:number/=10
        return SimpleNamespace(value=number)


def bank():
    b={}
    for n in ['tool_spindleSpeed','tool_feedCutting','tool_feedPlunge','tool_feedEntry','tool_feedExit',
              'tool_feedTransition','maximumStepdown','optimalLoad','loadDeviation','maximumLoad','doMultipleDepths']:
        b[n]=Parameter(b,n)
    b['optimalLoad'].expression='3.543122 mm';b['loadDeviation'].expression='optimalLoad * 0.1'
    b['maximumStepdown'].expression='10.26014 mm'
    return b


def test_optimized_radial_apply_writes_nominal_and_deviation_and_is_stable():
    b=bank();op=SimpleNamespace(strategy='adaptive2d',parameters=SimpleNamespace(itemByName=b.get))
    last=None
    for _ in range(3):
        result=calculate_operation(adaptive(nominal=b['optimalLoad'].value.value*10,
            peak=b['maximumLoad'].value.value*10,depth=b['maximumStepdown'].value.value*10))
        apply_cutting_result(op,{'capabilities':{},'operation_context':{}},result,None)
        actual=(b['optimalLoad'].value.value,b['loadDeviation'].value.value,b['maximumStepdown'].value.value)
        if last is not None:assert actual==pytest.approx(last)
        assert sum(actual[:2])*10==pytest.approx(result['result']['woc_mm'])
        last=actual


def test_optimized_radial_peak_mismatch_restores_every_attempted_expression():
    b=bank();old={k:v.expression for k,v in b.items()};result=calculate_operation(adaptive())
    b['_mismatch']=True
    op=SimpleNamespace(strategy='adaptive2d',parameters=SimpleNamespace(itemByName=b.get))
    with pytest.raises(ValueError,match='maximumLoad.*operation restored'):
        apply_cutting_result(op,{'capabilities':{},'operation_context':{}},result,None)
    assert {k:v.expression for k,v in b.items() if k!='_mismatch'}==old


def test_new_adaptive_without_a_prior_stepdown_still_plans_nominal_and_peak_separately():
    data=contour(strategy='adaptive2d',max_woc_mm=6.35,adaptive_radial_policy='depth_first',
        operation_context={'nominal_load_mm':1.489115283462403,'maximum_load_mm':1.6380268118086436})
    result=calculate_operation(data)
    assert result['result']['valid']
    plan=result['adaptive_engagement']
    assert plan['radial_controls']=='optimize'
    assert plan['nominal_woc_mm']+plan['load_deviation_mm']==pytest.approx(result['result']['woc_mm'])


def test_missing_native_radial_controls_refuse_optimized_apply_instead_of_treating_peak_as_nominal():
    with pytest.raises(ValueError,match='native optimalLoad'):
        calculate_operation(contour(strategy='adaptive2d',max_woc_mm=6.35,
            adaptive_radial_policy='depth_first',operation_context={'maximum_load_mm':1}))
