from types import SimpleNamespace

import pytest

from mymill_feeds.facing_passes import FacingRaster, calculate_facing_preferred, estimate_raster_time
from mymill_feeds.models import Range


def cut(depth, width, feed):
    return SimpleNamespace(result=SimpleNamespace(doc_mm=depth, woc_mm=width,
                                                 feed_mm_min=feed, valid=True))


def failed():
    return SimpleNamespace(result=None, error="No feasible cut")


def test_time_estimate_counts_depth_levels_rows_transverse_and_extra_links():
    result = estimate_raster_time(total_depth_mm=2, doc_mm=.75, woc_mm=20,
                                 feed_mm_min=600, raster=FacingRaster(100, 40, 5))
    assert result == {"depth_levels": 3, "rows_per_level": 3,
                      "estimated_distance_mm": 1050, "estimated_time_s": 105}


def test_equal_depth_pass_count_boundary_avoids_an_extra_final_level():
    exact = estimate_raster_time(total_depth_mm=2, doc_mm=2/3, woc_mm=100,
                                feed_mm_min=600, raster=FacingRaster(100, 0))
    shallow = estimate_raster_time(total_depth_mm=2, doc_mm=.65, woc_mm=100,
                                  feed_mm_min=600, raster=FacingRaster(100, 0))
    assert exact["depth_levels"] == 3
    assert shallow["depth_levels"] == 4


def test_deeper_lower_mrr_cut_can_win_by_avoiding_repeated_strokes():
    def solve(depth, width):
        if not depth.is_fixed:
            return cut(.2, 40, 3000)
        if depth.maximum == 2:
            return cut(2, 8, 1500) if not width.is_fixed else failed()
        return failed()
    out, info = calculate_facing_preferred(solve, doc_mm=Range(.1, 2),
        woc_mm=Range(1, 50), total_depth_mm=2, raster=FacingRaster(200, 50))
    assert out.result.doc_mm == 2
    assert info["estimated_time_s"] < info["baseline_estimated_time_s"]
    assert info["policy"] == "facing_raster_traverse_time"
    assert not info["global_optimality_proven"]
    assert not info["entry_engagement_verified"]


def test_fewer_depth_levels_do_not_win_when_extra_narrow_strokes_take_longer():
    def solve(depth, width):
        if not depth.is_fixed:
            return cut(.5, 40, 3000)
        if depth.maximum == 2 and not width.is_fixed:
            return cut(2, 1, 500)
        return failed()
    out, info = calculate_facing_preferred(solve, doc_mm=Range(.1, 2),
        woc_mm=Range(1, 50), total_depth_mm=2, raster=FacingRaster(200, 50))
    assert out.result.doc_mm == .5
    assert info["selected_source"] == "mrr_baseline"


def test_fixed_width_probes_can_land_on_a_better_row_count_boundary():
    def solve(depth, width):
        if not depth.is_fixed:
            return cut(1, 19, 1000)
        if not width.is_fixed:
            return cut(depth.maximum, 19, 1000)
        return cut(depth.maximum, width.maximum, 1000)
    out, info = calculate_facing_preferred(solve, doc_mm=Range.fixed(1),
        woc_mm=Range(10, 30), total_depth_mm=1, raster=FacingRaster(200, 40))
    assert out.result.woc_mm == 20
    assert info["selected_source"] == "raster_width_boundary"
    assert info["estimated_time_s"] < info["baseline_estimated_time_s"]


def test_valid_baseline_is_retained_when_every_extra_trial_fails():
    baseline = cut(.4, 30, 1000)
    out, info = calculate_facing_preferred(
        lambda d, w: failed() if d.is_fixed else baseline,
        doc_mm=Range(.1, 2), woc_mm=Range(1, 50), total_depth_mm=2,
        raster=FacingRaster(200, 50))
    assert out is baseline
    assert info["selected_source"] == "mrr_baseline"


def test_fixed_depth_reuses_baseline_width_to_choose_nearby_row_boundaries():
    calls = []
    def solve(depth, width):
        calls.append((depth, width))
        if not width.is_fixed:
            return cut(1, 6, 1000)
        return cut(1, width.maximum, 1000) if width.maximum <= 7 else failed()
    out, info = calculate_facing_preferred(solve, doc_mm=Range.fixed(1),
        woc_mm=Range(1, 50), total_depth_mm=1, raster=FacingRaster(200, 100))
    assert out.result.woc_mm == 6.25
    assert sum(not width.is_fixed for _, width in calls) == 1
    assert info["estimated_time_s"] < info["baseline_estimated_time_s"]


def test_unknown_geometry_prefers_deepest_valid_trial_and_reports_no_cost():
    def solve(depth, width):
        if not depth.is_fixed:
            return cut(.4, 30, 1000)
        return cut(depth.maximum, 1, 500) if depth.maximum <= 1 else failed()
    out, info = calculate_facing_preferred(solve, doc_mm=Range(.1, 2),
        woc_mm=Range(1, 50), total_depth_mm=2)
    assert out.result.doc_mm == 1
    assert info["cost_basis"] == "unavailable"
    assert info["estimated_time_s"] is None


def test_all_trials_respect_explicit_bounds_and_finite_budget():
    calls = []
    def solve(depth, width):
        calls.append((depth, width))
        assert 1.2 <= depth.minimum <= depth.maximum <= 2
        assert 3 <= width.minimum <= width.maximum <= 10
        return failed()
    baseline, info = calculate_facing_preferred(solve, doc_mm=Range(1.2, 2),
        woc_mm=Range(3, 10), total_depth_mm=1000, raster=FacingRaster(200, 100),
        max_solves=12)
    assert baseline.result is None
    assert len(calls) == info["solves"] == 12


def test_no_found_trial_returns_the_original_failure_instead_of_invalid_cut():
    baseline = failed()
    out, info = calculate_facing_preferred(lambda d, w: baseline,
        doc_mm=Range(.1, 2), woc_mm=Range(1, 50))
    assert out is baseline
    assert info["selected_source"] is None


def test_backend_errors_propagate():
    def broken(depth, width):
        raise RuntimeError("native protocol failure")
    with pytest.raises(RuntimeError, match="native protocol"):
        calculate_facing_preferred(broken, doc_mm=Range(.1, 2), woc_mm=Range(1, 50))


@pytest.mark.parametrize("result", [cut(3, 10, 1000), cut(1, 60, 1000)])
def test_solver_cannot_return_a_cut_outside_the_requested_bounds(result):
    with pytest.raises(RuntimeError, match="outside its requested bounds"):
        calculate_facing_preferred(lambda d, w: result,
            doc_mm=Range(.1, 2), woc_mm=Range(1, 50))


@pytest.mark.parametrize("args", [(0, 1, 0), (100, -1, 0), (100, 0, float("nan")),
                                   (True, 1, 0)])
def test_raster_geometry_requires_finite_declared_lengths(args):
    with pytest.raises(ValueError):
        FacingRaster(*args)


@pytest.mark.parametrize("total", [0, -1, float("nan"), float("inf"), True])
def test_invalid_known_removal_is_not_silently_treated_as_unknown(total):
    with pytest.raises(ValueError, match="Facing removal depth"):
        calculate_facing_preferred(lambda d, w: cut(1, 10, 1000),
            doc_mm=Range(.1, 2), woc_mm=Range(1, 50), total_depth_mm=total)
