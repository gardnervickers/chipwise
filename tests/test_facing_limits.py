from dataclasses import replace
import json
import math

import pytest

from mymill_feeds.facing_limits import resolve_facing_limits
from mymill_feeds.models import Range


def limits(**overrides):
    return dict(chipload_mm=dict(minimum=.04, maximum=.1), max_axial_doc_mm=2,
                source="Declared cutter / insert / aluminum data", basis="user_assumption") | overrides


def resolve(data=None, **overrides):
    return resolve_facing_limits(limits() if data is None else data,
        **(dict(aggressiveness=50, requested_max_doc_mm=9.6) | overrides))


@pytest.mark.parametrize("level,upper", [(0,.04), (50,.07), (100,.1)])
def test_aggression_changes_only_upper_bound_and_preserves_declared_provenance(level,upper):
    r=resolve(aggressiveness=level)
    assert r.chipload_mm.minimum == .04
    assert r.chipload_mm.maximum == pytest.approx(upper)
    assert r.original_chipload_mm == Range(.04,.1)
    assert r.max_doc_mm == 2
    assert r.requested_max_doc_mm == 9.6
    assert r.max_axial_doc_mm == 2
    assert r.basis == "user_assumption"
    assert not r.insert_load_validated
    assert r.source == limits()['source']
    json.dumps(r.as_dict(),allow_nan=False)


def test_operation_depth_cap_and_fixed_chipload_range():
    r=resolve(limits(chipload_mm=dict(minimum=.04,maximum=.04),basis='manufacturer'),
              requested_max_doc_mm=.5,aggressiveness=100)
    assert r.max_doc_mm == .5
    assert r.chipload_mm == Range.fixed(.04)
    assert not r.insert_load_validated  # Source declaration is not a load model.


@pytest.mark.parametrize("field", ['minimum','maximum'])
@pytest.mark.parametrize("value", [0,-1,math.nan,math.inf,True,'0.04',None])
def test_invalid_chipload_limits(field,value):
    d=limits();d['chipload_mm'][field]=value
    with pytest.raises(ValueError):resolve(d)


@pytest.mark.parametrize("value", [0,-1,math.inf,math.nan,True,None])
def test_invalid_declared_depth(value):
    with pytest.raises(ValueError):resolve(limits(max_axial_doc_mm=value))


@pytest.mark.parametrize("value", [-1,101,math.inf,math.nan,True,'50'])
def test_invalid_aggression(value):
    with pytest.raises(ValueError):resolve(aggressiveness=value)


@pytest.mark.parametrize("data", [None,{}, {'chipload_mm':{}},limits(source=' '),limits(source=None),
                                  limits(basis='inferred_from_operation'),
                                  limits(chipload_mm=dict(minimum=.1,maximum=.04))])
def test_missing_or_malformed_limits_do_not_fall_back(data):
    with pytest.raises(ValueError):
        resolve_facing_limits(data,aggressiveness=50,requested_max_doc_mm=2)


@pytest.mark.parametrize("value", [0,-1,math.inf,math.nan,True,None])
def test_invalid_requested_depth(value):
    with pytest.raises(ValueError):resolve(requested_max_doc_mm=value)


def test_calculator_retains_explicit_floor_instead_of_facing_strategy_scaling():
    from mymill_feeds.calculator import calculate
    from mymill_feeds.profiles import load_machine_profile,load_material_profile,load_strategy_profile,resolve_tool_by_id
    r=resolve(aggressiveness=0,requested_max_doc_mm=.5)
    out=calculate(load_machine_profile('mymill'),resolve_tool_by_id('face_mill_50mm_apkt1604'),
        load_material_profile('aluminum'),load_strategy_profile('facing'),
        doc_mm=Range(.1,r.max_doc_mm),woc_mm=Range.fixed(20),surface_speed=Range.fixed(100),
        chipload=r.chipload_mm,restarts=0)
    assert out.result is not None
    assert out.request.constraints.chipload_mm == Range.fixed(.04)
    assert out.result.chipload_mm == .04
    assert out.result.doc_mm <= .5


def test_infeasible_load_does_not_relax_chipload_floor():
    from mymill_feeds.calculator import calculate
    from mymill_feeds.profiles import load_machine_profile,load_material_profile,load_strategy_profile,resolve_tool_by_id
    r=resolve(aggressiveness=100)
    machine=replace(load_machine_profile('mymill'),spindle_power_kw=1e-7)
    out=calculate(machine,resolve_tool_by_id('face_mill_50mm_apkt1604'),load_material_profile('aluminum'),
        load_strategy_profile('facing'),doc_mm=Range(.1,r.max_doc_mm),woc_mm=Range.fixed(20),
        surface_speed=Range.fixed(100),chipload=r.chipload_mm,restarts=0)
    assert out.result is None
    assert out.request.constraints.chipload_mm.minimum == .04
    assert out.error
