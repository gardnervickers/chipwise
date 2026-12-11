"""Python-only input and result conversion at the automatic speed boundary."""
import pytest

from mymill_feeds.cutting_speed import resolve_automatic_surface_speed
from mymill_feeds.models import Range
from mymill_feeds.profiles import load_machine_profile, load_material_profile, load_strategy_profile, resolve_tool_by_id


def resolve(cap):
    return resolve_automatic_surface_speed(
        load_machine_profile("mymill"),
        resolve_tool_by_id("chicago_latrobe_57723_6mm_drill"),
        load_material_profile("aluminum"),
        load_strategy_profile("standard"),
        surface_speed=Range(20, 60),
        rpm_cap=cap,
    )


@pytest.mark.parametrize("cap", [float("nan"), float("inf"), True])
def test_rejects_non_numeric_or_non_json_caps(cap):
    with pytest.raises(ValueError, match="rpm_cap must be finite and positive"):
        resolve(cap)


@pytest.mark.parametrize("cap", [None, 2500])
def test_speed_resolution_preserves_optional_cap_in_python_dict(cap):
    assert resolve(cap).as_dict()["rpm_cap"] == cap
