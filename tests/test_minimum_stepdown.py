from types import SimpleNamespace

import pytest

from mymill_feeds.panel_cli import calculate_operation


def request(**changes):
    return {
        "strategy": "contour2d", "aggressiveness": 50,
        "max_doc_mm": 3, "max_woc_mm": .1, "min_doc_mm": 3,
        "material": "aluminum", "machine_profile": "mymill",
        "tool": {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                 "geometry": {"DC": 6.35, "NOF": 3, "LCF": 18, "LB": 25}},
        **changes,
    }


def test_equal_stepdown_bounds_hold_depth_while_calculating_feed():
    result = calculate_operation(request())
    assert result["result"]["valid"]
    assert result["preset"]["doc_mm"] == pytest.approx(3)
    assert result["preset"]["cutting_feedrate_mm_min"] > 0


@pytest.mark.parametrize("minimum", [0, -1, float("nan"), float("inf"), 3.1])
def test_invalid_minimum_is_rejected(minimum):
    with pytest.raises(ValueError, match="Minimum stepdown"):
        calculate_operation(request(min_doc_mm=minimum))


def test_minimum_obeys_effective_facing_axial_cap():
    data = request(strategy="face", min_doc_mm=2, max_doc_mm=3, max_woc_mm=25,
                   facing_limits={"chipload_mm": {"minimum": .04, "maximum": .08},
                                  "max_axial_doc_mm": 1.5, "source": "Test", "basis": "user_assumption"})
    data["tool"].update(type="face mill")
    data["tool"]["geometry"].update(DC=50, LCF=12, LB=48)
    with pytest.raises(ValueError, match=r"Minimum stepdown.*1.5 mm"):
        calculate_operation(data)


def test_minimum_can_raise_adaptive_depth_without_changing_radial_engagement():
    data = request(strategy="adaptive2d", min_doc_mm=2, max_woc_mm=1,
                   operation_engagement={"doc_mm": 1, "woc_mm": 1}, operation_context={"maximum_load_mm":1})
    out=calculate_operation(data)
    assert 2<=out["result"]["doc_mm"]<=3
    assert out["adaptive_engagement"]["nominal_woc_mm"]==1
    assert out["result"]["woc_mm"]==1


@pytest.mark.parametrize("minimum", [None, .2, 3])
def test_fallback_respects_explicit_floor_and_keeps_automatic_behavior(monkeypatch, minimum):
    import mymill_feeds.panel_cli as panel

    depths = []

    def no_cut(*args, **kwargs):
        depths.append(kwargs["doc_mm"])
        return SimpleNamespace(result=None, best_attempt=None, error="No valid cut")

    monkeypatch.setattr(panel, "calculate", no_cut)
    with pytest.raises(ValueError, match="minimum stepdown" if minimum else "No valid cut"):
        calculate_operation(request(strategy="adaptive2d", max_doc_mm=6, max_woc_mm=1, min_doc_mm=minimum))
    assert len(depths) > 1
    if minimum is not None:
        assert all(depth.minimum >= minimum-1e-9 and depth.maximum<=6 for depth in depths)
        assert any(depth.minimum == pytest.approx(minimum) for depth in depths)
    else:
        assert min(depth.minimum for depth in depths) < depths[0].minimum


def test_null_minimum_matches_omitted_setting():
    data = request(min_doc_mm=None)
    with_null = calculate_operation(data)
    del data["min_doc_mm"]
    omitted = calculate_operation(data)
    assert with_null["preset"] == omitted["preset"]


def test_impossible_full_width_contour_reports_floor_instead_of_shrinking_it():
    with pytest.raises(ValueError, match="requested minimum stepdown of 18 mm was kept"):
        calculate_operation(request(min_doc_mm=18, max_doc_mm=18, max_woc_mm=6.35))


@pytest.mark.parametrize("flute,stickout,expected", [(18,25,18),(26,12,12)])
def test_maximum_above_tool_reach_is_capped_before_depth_search(flute,stickout,expected):
    data=request(max_doc_mm=100,min_doc_mm=None)
    data["tool"]["geometry"].update(LCF=flute,LB=stickout)
    out=calculate_operation(data)
    assert out["result"]["valid"]
    assert out["depth_preference"]["target_mm"]==expected
    assert out["preset"]["doc_mm"]<=expected
    assert out["stepdown_limits"]["requested_max_mm"]==100
    assert out["stepdown_limits"]["effective_max_mm"]==expected
    assert out["stepdown_limits"]["limited_by_tool"]


def test_minimum_above_tool_reach_remains_an_error_after_maximum_is_capped():
    with pytest.raises(ValueError,match=r"Minimum stepdown.*available maximum stepdown \(18 mm\)"):
        calculate_operation(request(max_doc_mm=100,min_doc_mm=19))


def test_minimum_at_tool_reach_is_preserved_when_maximum_is_capped():
    out=calculate_operation(request(max_doc_mm=100,min_doc_mm=18))
    assert out["preset"]["doc_mm"]==18


def test_lower_user_ceiling_is_preserved():
    out=calculate_operation(request())
    assert out["stepdown_limits"]["effective_max_mm"]==3
    assert not out["stepdown_limits"]["limited_by_tool"]


def test_tool_cap_below_adaptive_source_depth_preserves_radial_controls():
    data=request(strategy="adaptive2d",max_doc_mm=100,min_doc_mm=None,max_woc_mm=1,
                 operation_engagement={"doc_mm":30,"woc_mm":.1},
                 operation_context={"maximum_load_mm":.11})
    out=calculate_operation(data)
    assert out["result"]["valid"]
    assert out["depth_preference"]["target_mm"]==18
    assert out["preset"]["doc_mm"]<=18
    assert out["adaptive_engagement"]["nominal_woc_mm"]==.1


@pytest.mark.parametrize("maximum", [0,-1,float("nan"),float("inf")])
def test_automatic_tool_cap_does_not_repair_invalid_requested_maximum(maximum):
    with pytest.raises(ValueError,match="Maximum stepdown"):
        calculate_operation(request(max_doc_mm=maximum,min_doc_mm=None))


def test_facing_axial_limit_and_tool_reach_both_constrain_the_ceiling():
    data=request(strategy="face",max_doc_mm=100,min_doc_mm=None,max_woc_mm=25,
                 facing_limits={"chipload_mm":{"minimum":.04,"maximum":.08},
                                "max_axial_doc_mm":30,"source":"Test","basis":"user_assumption"})
    data["tool"].update(type="face mill")
    data["tool"]["geometry"].update(DC=50,LCF=12,LB=48)
    out=calculate_operation(data)
    assert out["result"]["valid"]
    assert out["stepdown_limits"]["profile_max_mm"]==30
    assert out["stepdown_limits"]["effective_max_mm"]==12
    assert out["preset"]["doc_mm"]<=12
