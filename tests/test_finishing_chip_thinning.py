"""Finishing raises the feed for radial chip thinning by default; each operation can turn it off."""
import copy
from dataclasses import replace

import pytest

from mymill_feeds.models import StrategyProfile
from mymill_feeds.panel_cli import calculate_operation
from mymill_feeds.profiles import _build_strategy_profile, builtin_override_notes, load_strategy_profile

TIGER = {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
         "geometry": {"DC": 6.35, "NOF": 3, "LCF": 19.05, "LB": 20.0, "helix_angle": 45.0}}


def contour(max_woc_mm, **extra):
    return {"strategy": "contour2d", "aggressiveness": 50, "material": "aluminum", "machine_profile": "mymill",
            "machine_limits": {}, "operation_context": {}, "tool": copy.deepcopy(TIGER),
            "max_doc_mm": 12.0, "max_woc_mm": max_woc_mm, **extra}


def test_strategy_default_is_on_for_adaptive_and_finishing():
    for name in ("profile_finishing", "pocket_finishing", "adaptive_roughing"):
        assert load_strategy_profile(name).resolved_radial_chip_thinning, name
    for name in ("standard", "slotting", "facing"):
        assert not load_strategy_profile(name).resolved_radial_chip_thinning, name
    # A profile without the field infers it from its name, like the deflection policy.
    assert StrategyProfile(name="my_finishing").resolved_radial_chip_thinning
    assert not StrategyProfile(name="my_finishing", radial_chip_thinning=False).resolved_radial_chip_thinning
    with pytest.raises(ValueError, match="true, false or left out"):
        _build_strategy_profile({"name": "my_finishing", "radial_chip_thinning": "yes"})


def test_an_override_is_compared_by_the_setting_that_applies():
    finishing = load_strategy_profile("profile_finishing")
    assert builtin_override_notes(strategy=replace(finishing, radial_chip_thinning=None)) == []
    notes = builtin_override_notes(strategy=replace(finishing, radial_chip_thinning=False))
    assert len(notes) == 1 and "radial chip thinning False (built-in True)" in notes[0]


def test_quarter_inch_finishing_wall_in_6061_keeps_its_chipload():
    result = calculate_operation(contour(0.25))
    assert result["result"]["feed_mm_min"] == pytest.approx(1005, rel=0.02)
    assert result["calculation_mode"]["radial_chip_thinning_enabled"] is True
    assert not any("may rub" in warning for warning in result["warnings"])
    assert any(warning.startswith("Feed is raised 2.57x for radial chip thinning") and "inner corners" in warning
               for warning in result["warnings"])


def test_handled_in_cam_keeps_the_programmed_feed():
    result = calculate_operation(contour(0.25, radial_chip_thinning=False))
    assert result["result"]["feed_mm_min"] == pytest.approx(391, rel=0.02)
    assert any("may rub" in warning for warning in result["warnings"])
    assert not any("Feed is raised" in warning for warning in result["warnings"])


def test_full_width_and_roughing_contours_are_unchanged():
    full = calculate_operation(contour(6.35, max_doc_mm=3.0))
    assert full["result"]["feed_diagnostics"]["radial_feed_multiplier"] == 1
    assert full["result"]["feed_mm_min"] == pytest.approx(391, rel=0.02)
    assert not any("Feed is raised" in warning for warning in full["warnings"])
    rough = calculate_operation(contour(0.25, calculation_mode="roughing"))
    assert rough["result"]["feed_diagnostics"]["radial_feed_multiplier"] == 1
    assert not any("Feed is raised" in warning for warning in rough["warnings"])
