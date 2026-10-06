from dataclasses import replace
import math

import pytest

from mymill_feeds.calculator import calculate
from mymill_feeds.cutting_speed import resolve_automatic_surface_speed
from mymill_feeds.models import Range, ToolMaterialOverride
from mymill_feeds.profiles import load_machine_profile, load_material_profile, load_strategy_profile, resolve_tool_by_id


def inputs(family='drill'):
    tool_id = 'face_mill_50mm_apkt1604' if family == 'face_mill' else 'chicago_latrobe_57723_6mm_drill'
    return (load_machine_profile('mymill'), replace(resolve_tool_by_id(tool_id), family=family, material_overrides={}),
            load_material_profile('aluminum'), load_strategy_profile('facing' if family == 'face_mill' else 'standard'))


@pytest.mark.parametrize('family', ['drill', 'spot_drill', 'face_mill'])
def test_generic_speed_defaults_available_without_explicit_input(family):
    resolved=resolve_automatic_surface_speed(*inputs(family))
    assert resolved.source == ('generic_facing' if family == 'face_mill' else 'generic_drilling')
    assert resolved.warnings


@pytest.mark.parametrize('family', ['drill', 'spot_drill', 'face_mill'])
def test_automatic_speed_is_optimized_and_optional_cap_is_independent(family):
    m,t,mat,s=inputs(family)
    speed=Range(100, 300) if family == 'face_mill' else Range(20, 60)
    cap=1600 if family == 'face_mill' else 2500
    for rpm_cap in (None, cap):
        resolved=resolve_automatic_surface_speed(m,t,mat,s,surface_speed=speed,rpm_cap=rpm_cap)
        outcome=calculate(m,t,mat,s,doc_mm=Range.fixed(.1),
            woc_mm=Range.fixed(10 if family == 'face_mill' else t.diameter_mm),
            surface_speed=resolved.surface_speed_m_min, chipload=Range.fixed(.01),
            rpm_cap=rpm_cap,restarts=0)
        assert outcome.result.valid
        expected=min(speed.maximum*1000/(math.pi*t.diameter_mm),m.max_rpm,rpm_cap or m.max_rpm)
        assert outcome.result.rpm == pytest.approx(expected,rel=1e-5)
        if family != 'face_mill':
            assert outcome.result.feed_mm_min/outcome.result.rpm == pytest.approx(.01)
            assert outcome.result.feed_diagnostics.feed_per_tooth_mm is None
        assert resolved.source == 'explicit'
        assert resolved.strategy_scale == 1
        assert resolved.as_dict()['rpm_cap'] == rpm_cap


def test_stored_override_source_and_explicit_precedence():
    m,t,mat,s=inputs('face_mill')
    t=replace(t,material_overrides={'aluminum':ToolMaterialOverride(surface_speed_m_min=Range(100,200))})
    stored=resolve_automatic_surface_speed(m,t,mat,s)
    assert stored.source == 'tool_material_override'
    assert stored.surface_speed_m_min == Range(95,190)
    explicit=resolve_automatic_surface_speed(m,t,mat,s,surface_speed=Range(120,210))
    assert explicit.surface_speed_m_min == Range(120,210)
    assert explicit.source == 'explicit'


def test_cap_below_recommended_speed_does_not_silently_lower_source_minimum():
    with pytest.raises(ValueError, match='does not overlap'):
        resolve_automatic_surface_speed(*inputs(),surface_speed=Range(20,60),rpm_cap=500)


@pytest.mark.parametrize('cap', [0,-1,float('nan'),float('inf'),True])
def test_bad_caps_rejected(cap):
    with pytest.raises(ValueError,match='finite and positive'):
        resolve_automatic_surface_speed(*inputs(),surface_speed=Range(20,60),rpm_cap=cap)


@pytest.mark.parametrize('family', ['flat_endmill', 'single_flute_endmill', 'bullnose_endmill'])
def test_facing_endmill_accepts_explicit_speed_without_generic_fallback(family):
    m,t,mat,s=inputs('face_mill')
    t=replace(t,family=family)
    resolved=resolve_automatic_surface_speed(m,t,mat,s,surface_speed=Range(100,200))
    assert resolved.surface_speed_m_min == Range(100,200)
    assert resolved.source == 'explicit'
    assert resolve_automatic_surface_speed(m,t,mat,s).source == 'generic_facing'
    with pytest.raises(ValueError,match='supports'):
        resolve_automatic_surface_speed(m,t,mat,load_strategy_profile('standard'),surface_speed=Range(100,200))


@pytest.mark.parametrize('material', ['aluminum','a36_hot_rolled','brass','cast_iron',
                                      'stainless_steel','acetal','machinable_wax'])
@pytest.mark.parametrize('tool_material', ['hss','carbide'])
@pytest.mark.parametrize('family', ['drill','spot_drill','face_mill'])
def test_defaults_cover_bundled_materials_and_tool_materials(material,tool_material,family):
    m,t,_,s=inputs(family)
    t=replace(t,tool_material=tool_material)
    m=replace(m,min_rpm=10)
    resolved=resolve_automatic_surface_speed(m,t,load_material_profile(material),s)
    assert resolved.surface_speed_m_min.minimum > 0
    assert resolved.surface_speed_m_min.maximum >= resolved.surface_speed_m_min.minimum
    assert resolved.max_rpm == m.max_rpm
    assert resolved.machine_surface_speed_scale == m.surface_speed_scale


def test_drill_speed_is_family_specific_and_calibration_scales_upper_end():
    m,t,mat,s=inputs()
    r=resolve_automatic_surface_speed(replace(m,max_rpm=10000),t,mat,s)
    assert r.source_range_m_min.minimum == pytest.approx(150*.3048)
    assert r.source_range_m_min.maximum == pytest.approx(300*.3048*m.surface_speed_scale)
    assert r.reference_urls and r.basis == 'generic_drill_technical_table'
    t=replace(t,tool_material='carbide')
    r=resolve_automatic_surface_speed(replace(m,max_rpm=10000),t,mat,s)
    assert r.source_range_m_min.minimum == pytest.approx(150*.3048)
    assert r.source_range_m_min.maximum == pytest.approx(400*.3048*m.surface_speed_scale)


def test_spindle_limited_generic_can_run_below_table_but_override_is_strict():
    m,t,mat,s=inputs()
    m=replace(m,max_rpm=1000)
    r=resolve_automatic_surface_speed(m,t,mat,s)
    reachable=math.pi*t.diameter_mm*1000/1000
    assert r.surface_speed_m_min == Range.fixed(reachable)
    assert r.below_source_minimum and r.machine_limited
    assert any('below' in w for w in r.warnings)
    with pytest.raises(ValueError,match='does not overlap'):
        resolve_automatic_surface_speed(m,t,mat,s,surface_speed=Range(45.72,91.44))
    t=replace(t,material_overrides={'aluminum':ToolMaterialOverride(surface_speed_m_min=Range(45.72,91.44))})
    with pytest.raises(ValueError,match='does not overlap'):
        resolve_automatic_surface_speed(m,t,mat,s)


@pytest.mark.parametrize('diameter,expected',[(4,4250),(6.5,4030.09698)])
def test_user_aluminum_drills_choose_rpm_without_old_starting_value(diameter,expected):
    m,t,mat,s=inputs('spot_drill' if diameter==4 else 'drill')
    t=replace(t,diameter_mm=diameter)
    r=resolve_automatic_surface_speed(m,t,mat,s)
    outcome=calculate(m,t,mat,s,doc_mm=Range.fixed(.1),woc_mm=Range.fixed(diameter),
        surface_speed=r.surface_speed_m_min,chipload=Range.fixed(.025),restarts=0)
    assert outcome.result.valid
    assert outcome.result.rpm == pytest.approx(expected,rel=1e-5)
    assert outcome.result.feed_mm_min/outcome.result.rpm == pytest.approx(.025)


def test_explicit_overrides_ignore_generic_machine_speed_scale():
    m,t,mat,s=inputs()
    r=resolve_automatic_surface_speed(replace(m,surface_speed_scale=.1),t,mat,s,surface_speed=Range(20,60))
    assert r.source_range_m_min == Range(20,60)
    assert r.machine_surface_speed_scale == 1


def test_proxy_assumptions_are_exposed():
    m,t,mat,s=inputs()
    r=resolve_automatic_surface_speed(m,t,load_material_profile('machinable_wax'),s)
    assert r.basis == 'generic_plastics_proxy'
    assert any('plastics' in w for w in r.warnings)


def test_generic_default_cannot_exceed_machine_minimum_to_force_overlap():
    m,t,mat,s=inputs()
    with pytest.raises(ValueError,match='does not overlap'):
        resolve_automatic_surface_speed(replace(m,min_rpm=15000,max_rpm=16000),t,mat,s)
