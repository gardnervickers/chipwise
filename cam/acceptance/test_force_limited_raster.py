import math

import pytest

from force_limited_raster import native_bin_dir, raster, verify


@pytest.mark.parametrize("step", [3.0, 1.5, 0.75])
def test_readback_and_simulation_agree_with_steady_row_force(step, tmp_path):
    result = verify(raster(step), native_bin_dir(), tmp_path)
    # Two straight opposite teeth and at most 90° immersion. Peak occurs
    # at the immersed endpoint of the arc. Feed per tooth is 0.060 mm.
    angle = math.acos(1 - step / 3)
    expected = math.hypot(1000, 300) * 2 * 0.060 * math.sin(angle)
    assert result.bound_n == pytest.approx(expected)
    assert result.sampled_n == pytest.approx(expected, abs=0.5)
    assert result.line > 0
    assert (max(result.bound_n, result.sampled_n) <= 100) == (step == 0.75)


def test_one_posted_feed_override_changes_the_verdict(tmp_path):
    code = raster(0.75).replace("G1 X25", "G1 X25 F1200", 1)
    result = verify(code, native_bin_dir(), tmp_path)
    assert result.sampled_n > 160
    assert result.bound_n > 160


def test_unfinished_cut_cannot_pass_the_budget(tmp_path):
    code = raster(3).replace("G1 Y6.0", "G1 Y3.0")
    with pytest.raises(ValueError, match="leave required stock"):
        verify(code, native_bin_dir(), tmp_path)


def test_injected_strategy_must_finish_the_cut_at_the_prescribed_feed(tmp_path):
    from force_limited_raster import StraightFluteShear, try_strategy

    def candidates():
        yield "slow down", raster(0.75).replace("F600", "F150")
        yield "skip the last strip", raster(3).replace("G1 Y6.0", "G1 Y3.0")
        yield "narrow rows", raster(0.75)

    law = StraightFluteShear()
    attempts = list(try_strategy(candidates, law, 100, law.metric, native_bin_dir(), tmp_path))
    assert [attempt.accepted for attempt in attempts] == [False, False, True]
    assert "prescribed" in attempts[0].reason
    assert "leave required stock" in attempts[1].reason
    assert attempts[-1].check.bound_n < 100


def test_mean_work_law_cannot_certify_a_peak_force_budget(tmp_path):
    from engagement_force import SpecificEnergy, StraightFluteShear
    from force_limited_raster import try_strategy

    law = SpecificEnergy(1000)
    check = verify(raster(3), native_bin_dir(), tmp_path, law=law)
    # A half-diameter stepover removes a 3 × 2 mm² cross section per mm.
    expected = 1000 * 3 * 2 * 600 / (math.tau * 3 * 5000)
    assert check.sampled_n == pytest.approx(expected, abs=0.05)
    assert check.bound_n == pytest.approx(expected)
    assert check.accepted(100, law.metric)
    with pytest.raises(ValueError, match="Budget requires"):
        check.accepted(100, StraightFluteShear.metric)
    with pytest.raises(ValueError, match="Budget requires"):
        list(try_strategy(lambda: [], law, 100, StraightFluteShear.metric, native_bin_dir(), tmp_path))


def sector_reading(records):
    sectors = [{"startDeg": lo, "endDeg": hi, "depthMm": d, "sweptAreaMm2PerRad": q}
               for lo, hi, d, q in records]
    return {"status": "ok", "motion": "lateral", "rapid": False, "rapidContact": None,
            "sectors": sectors, "endContactFraction": 0,
            "sweptAreaMm2": sum(math.radians(hi - lo) * q for lo, hi, _, q in records)}


def test_straight_teeth_use_local_depth_on_disconnected_stock():
    from engagement_force import StraightFluteShear

    reading = sector_reading([(-75, -65, 2, 2), (-10, 10, 0.1, 0.29)])
    feed = {"feed_mm_min": 600, "spindle_rpm": 5000, "spindle_direction": "cw"}
    peak = StraightFluteShear().evaluate(reading, feed, {"shape": "flat"})
    expected = math.hypot(1000, 300) * 0.060 * 2 * math.cos(math.radians(65))
    assert peak == pytest.approx(expected)


def test_four_teeth_sum_at_the_same_phase_under_asymmetric_axial_contact():
    from engagement_force import SectorFluxPeak

    reading = sector_reading([(-180, -90, 1, 2), (0, 90, 1, 1), (90, 180, 1, 4)])
    reading.update(motion="ramp", endContactFraction=0.2)
    feed = {"feed_mm_min": 600, "spindle_rpm": 5000, "spindle_direction": "cw"}
    law = SectorFluxPeak(1200, 500, 300, flutes=4)
    actual = law.evaluate(reading, feed, {"radius": 3})
    # Every phase is a rotation of four quadrant weights [1, 4, 2, 0].
    # Opposed tooth differences set the XY resultant. All axial forces add.
    expected = (0.03 / 3) * math.hypot(1300 * math.hypot(1 - 2, 4 - 0), 300 * 7)
    assert actual == pytest.approx(expected)


def test_missing_sector_info_and_missing_continuous_proof_fail_closed(tmp_path):
    from engagement_force import SectorFluxPeak, StraightFluteShear

    reading = sector_reading([(-90, 0, 1, 2)])
    feed = {"feed_mm_min": 600, "spindle_rpm": 5000, "spindle_direction": "cw"}
    reading.pop("sectors")
    with pytest.raises(ValueError, match="detailed"):
        SectorFluxPeak().evaluate(reading, feed, {"radius": 3})
    reading["sectors"] = []
    with pytest.raises(ValueError, match="does not integrate"):
        SectorFluxPeak().evaluate(reading, feed, {"radius": 3})

    class SampleOnly(StraightFluteShear):
        row_bound = None

    with pytest.raises(ValueError, match="no continuous"):
        verify(raster(3), native_bin_dir(), tmp_path, law=SampleOnly())


@pytest.mark.parametrize("modal", ["G64 P1.0", "T7 M6", "G55"])
def test_out_of_model_posted_program_cannot_be_certified(modal, tmp_path):
    code = raster(0.75).replace("S5000 M3", f"{modal}\nS5000 M3")
    with pytest.raises(ValueError):
        verify(code, native_bin_dir(), tmp_path)
