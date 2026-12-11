"""A spindle that cannot reach catalog speed may slow to its peak-torque RPM, but only when it must."""
import copy

import pytest

from mymill_feeds.panel_cli import calculate_operation

KODIAK_3_8 = {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
              "geometry": {"DC": 9.525, "NOF": 3, "LCF": 22.2, "LB": 30.0, "helix_angle": 45.0}}


def adaptive(aggressiveness):
    return {"strategy": "adaptive2d", "aggressiveness": aggressiveness, "material": "aluminum",
            "machine_profile": "mymill", "machine_limits": {}, "operation_context": {"maximum_load_mm":1.43},
            "tool": copy.deepcopy(KODIAK_3_8), "max_doc_mm": 19.05, "max_woc_mm": 9.525,
            "operation_engagement": {"doc_mm": 19.05, "woc_mm": 1.43}}


def test_torque_bound_adaptive_in_6061_slows_to_3500_rpm_instead_of_failing():
    result = calculate_operation(adaptive(50))
    assert result["result"]["rpm"] == pytest.approx(3500, rel=0.01)
    assert result["result"]["feed_mm_min"] == pytest.approx(1142, rel=0.02)
    assert any("may drop to 3500 rpm" in warning for warning in result["warnings"])


def test_cut_that_fits_at_top_speed_is_unchanged():
    result = calculate_operation(adaptive(100))
    assert result["result"]["rpm"] == pytest.approx(4250)
    assert not any("may drop to" in warning for warning in result["warnings"])
