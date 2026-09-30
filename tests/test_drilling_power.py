import math
from dataclasses import replace

import pytest

from mymill_feeds.engine import evaluate_cut
from mymill_feeds.models import CutConstraints, Range, RecommendationRequest
from mymill_feeds.profiles import load_machine_profile, load_material_profile, resolve_tool_by_id


def request_for(tool_id):
    return RecommendationRequest(
        machine=load_machine_profile('mymill'),
        tool=resolve_tool_by_id(tool_id),
        material=load_material_profile('aluminum'),
        constraints=CutConstraints(doc_mm=Range(0.1, 10), woc_mm=Range(0.1, 6.35),
                                   surface_speed_m_min=Range.fixed(20), chipload_mm=Range.fixed(0.05)),
    )


def evaluate(request, depth, width=6):
    return evaluate_cut(request, surface_speed_m_min=20, chipload_mm=0.05, woc_mm=width, doc_mm=depth)


def test_drill_removal_rate_is_area_times_feed_not_hole_depth():
    request = request_for('chicago_latrobe_57723_6mm_drill')
    shallow, deep = [evaluate(request, depth) for depth in (1, 10)]
    assert shallow.mrr_cm3_min == pytest.approx(math.pi * 3**2 * shallow.feed_mm_min / 1000)
    assert shallow.mrr_cm3_min == pytest.approx(1.5)
    assert deep.mrr_cm3_min == shallow.mrr_cm3_min
    assert deep.power_kw == shallow.power_kw
    assert deep.torque_nm == shallow.torque_nm
    # Power feasibility must not change just because the hole is deeper.
    limited = replace(request, machine=replace(request.machine, spindle_power_kw=shallow.power_kw / 2))
    for depth in (1, 10):
        assert 'power_max' in evaluate(limited, depth).violations


def test_spot_drill_uses_documented_full_diameter_load_bound():
    request = request_for('hss_5mm_spot_drill')
    shallow, deep = [evaluate(request, depth, width=5) for depth in (0.1, 2)]
    assert shallow.mrr_cm3_min == pytest.approx(math.pi * 2.5**2 * shallow.feed_mm_min / 1000)
    assert deep.power_kw == shallow.power_kw


def test_milling_keeps_rectangular_engagement_model():
    request = request_for('speed_tiger_1_4_3fl')
    shallow, deep = [evaluate(request, depth, width=1) for depth in (1, 2)]
    assert shallow.mrr_cm3_min == pytest.approx(shallow.feed_mm_min / 1000)
    assert deep.mrr_cm3_min == pytest.approx(2 * shallow.mrr_cm3_min)
