"""Independent numerical checks for the core feed-correction contract."""
import math
from dataclasses import replace

import pytest

from mymill_feeds.calculator import calculate
from mymill_feeds.engine import evaluate_cut
from mymill_feeds.models import CutConstraints, Range, RecommendationRequest
from mymill_feeds.profiles import (
    load_machine_profile, load_material_profile, load_strategy_profile, resolve_tool_by_id,
)


def request(*, adaptive=False, override=None):
    tool = resolve_tool_by_id("speed_tiger_1_4_3fl")
    return RecommendationRequest(
        machine=load_machine_profile("mymill"), tool=tool,
        material=load_material_profile("aluminum"),
        constraints=CutConstraints(
            doc_mm=Range.fixed(1), woc_mm=Range.fixed(.635),
            surface_speed_m_min=Range.fixed(math.pi * 6.35 * 2000 / 1000),
            chipload_mm=Range.fixed(.025), adaptive=adaptive,
            radial_chip_thinning=override,
        ),
    )


def evaluate(req):
    return evaluate_cut(req, **{
        name: getattr(req.constraints, name).minimum
        for name in ("surface_speed_m_min", "chipload_mm", "woc_mm", "doc_mm")
    })


@pytest.mark.parametrize("adaptive,override,enabled", [
    (False, None, False), (True, None, True),
    (False, True, True), (True, False, False),
])
def test_explicit_radial_correction_preserves_legacy_default(adaptive, override, enabled):
    cut = evaluate(request(adaptive=adaptive, override=override))
    assert cut.valid
    # At 10% radial engagement sin(acos(0.8)) = 0.6.
    expected_feed = 250 if enabled else 150
    assert cut.rpm == pytest.approx(2000)
    assert cut.feed_mm_min == pytest.approx(expected_feed)
    assert cut.mrr_cm3_min == pytest.approx(expected_feed * .635 / 1000)
    d = cut.as_dict()["feed_diagnostics"]
    assert d["feed_per_tooth_mm"] == pytest.approx(expected_feed / 6000)
    assert d["feed_per_revolution_mm"] == pytest.approx(expected_feed / 2000)
    assert d["radial_chip_thinning_enabled"] is enabled
    assert d["radial_feed_multiplier"] == pytest.approx(1 / .6 if enabled else 1)
    assert d["axial_feed_multiplier"] == 1


@pytest.mark.parametrize("fraction", [.5 - 1e-7, .5, .5 + 1e-7, 1.0])
def test_radial_correction_is_continuous_at_half_diameter(fraction):
    req = request(override=True)
    req = replace(req, constraints=replace(req.constraints, woc_mm=Range.fixed(6.35 * fraction)))
    cut = evaluate(req)
    assert cut.valid
    assert cut.feed_mm_min == pytest.approx(150, rel=1e-10)


def test_drilling_keeps_feed_per_revolution_and_never_radial_correction():
    req = request(adaptive=True, override=True)
    req = replace(req, tool=resolve_tool_by_id("chicago_latrobe_57723_6mm_drill"),
                  constraints=replace(req.constraints, woc_mm=Range.fixed(6)))
    cut = evaluate(req)
    assert cut.valid
    assert cut.feed_diagnostics.feed_per_tooth_mm is None
    assert cut.feed_diagnostics.feed_per_revolution_mm == pytest.approx(.025)
    assert not cut.feed_diagnostics.radial_chip_thinning_enabled
    assert cut.feed_diagnostics.radial_feed_multiplier == 1


def test_disabling_radial_correction_preserves_existing_ballnose_axial_model():
    req = request(override=False)
    req = replace(req, tool=replace(req.tool, ballnose=True))
    cut = evaluate(req)
    assert cut.valid
    assert cut.feed_diagnostics.radial_feed_multiplier == 1
    assert cut.feed_diagnostics.axial_feed_multiplier > 1
    assert cut.feed_diagnostics.feed_per_tooth_mm == pytest.approx(
        .025 * cut.feed_diagnostics.axial_feed_multiplier)


def test_calculator_exposes_override_without_changing_strategy():
    req = request()
    outcome = calculate(
        req.machine, req.tool, req.material, load_strategy_profile("standard"),
        doc_mm=req.constraints.doc_mm, woc_mm=req.constraints.woc_mm,
        surface_speed=req.constraints.surface_speed_m_min, chipload=req.constraints.chipload_mm,
        radial_chip_thinning=True,
    )
    assert outcome.error is None
    assert outcome.request.constraints.adaptive is False
    assert outcome.result.feed_mm_min == pytest.approx(250)


@pytest.mark.parametrize("bad", ["false", "true", 0, 1])
def test_correction_option_rejects_truthy_non_booleans(bad):
    cut = evaluate(request(override=bad))
    assert not cut.valid
    assert cut.feed_diagnostics is None
