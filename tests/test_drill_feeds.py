"""Drill feed presentation and palette inputs."""
import copy
from pathlib import Path

import pytest

from mymill_feeds.calculator import resolve_defaults
from mymill_feeds.models import ToolProfile
from mymill_feeds.panel_cli import calculate_operation
from mymill_feeds.profiles import clear_profile_cache, load_machine_profile, load_material_profile, load_strategy_profile

DATA = Path(__file__).parent.parent / "mymill_feeds"


def test_drill_table_summary_names_the_stock_and_tool_material():
    tool = ToolProfile(name="6.35 mm", family="drill", tool_material="hss",
                       diameter_mm=6.35, flutes=2, stickout_mm=83.5)
    defaults = resolve_defaults(load_machine_profile("mymill"), tool, load_material_profile("steel_1018"),
                                load_strategy_profile("standard"))
    assert defaults["chipload"].summary.startswith("drill feed table steel_1018/hss")


def palette_request(material, diameter, feed_per_rev=None, tool_type="drill", tool_material="hss"):
    request = {"strategy": "drill", "aggressiveness": 50, "material": material, "machine_profile": "mymill",
               "machine_limits": {}, "operation_context": {"cycle_type": "chip-breaking"},
               "tool": {"type": tool_type, "BMC": tool_material, "unit": "millimeters",
                        "geometry": {"DC": diameter, "NOF": 2, "LCF": 8 * diameter, "LB": 10 * diameter}}}
    if feed_per_rev is not None:
        request["drill_feed_per_rev_mm"] = feed_per_rev
    return copy.deepcopy(request)


@pytest.mark.parametrize("missing", [None, 0])
def test_palette_takes_the_tables_feed_when_the_operation_has_none(missing):
    request = palette_request("steel_1018", 6.35)
    request["drill_feed_per_rev_mm"] = missing
    result = calculate_operation(request)
    assert result["result"]["valid"]
    assert result["preset"]["feed_per_revolution_mm"] <= 0.1778 * 0.75 + 1e-9
    assert ("The operation has no feed per revolution, so the feed comes from 0.076-0.178 mm/rev (RedLine's HSS drill "
            "feeds for a 6.35 mm drill in steel_1018, 1/8-1/4 in band, medium to heavy).") in result["warnings"]
    assert any(warning.startswith("Drill feed/rev is bounded by the drill table's 0.178 mm/rev")
               for warning in result["warnings"])


def test_palette_checks_the_operations_feed_against_the_table():
    high = calculate_operation(palette_request("steel_1018", 6.35, feed_per_rev=0.3))["warnings"]
    assert ("The operation's 0.300 mm/rev is above 0.076-0.178 mm/rev (RedLine's HSS drill feeds for a 6.35 mm drill "
            "in steel_1018, 1/8-1/4 in band, medium to heavy); check it against the drill maker's feed.") in high
    within = calculate_operation(palette_request("steel_1018", 6.35, feed_per_rev=0.19))["warnings"]
    assert not any("check it against the drill maker's feed" in warning for warning in within)
    assert any(warning.startswith("Drill feed/rev is bounded by the operation's 0.190 mm/rev") for warning in within)


def test_palette_needs_a_feed_where_the_table_has_none(monkeypatch, tmp_path):
    with pytest.raises(ValueError, match="Enter a maximum feed per revolution: the drill feed table covers twist "
                                         "drills, not spot drills"):
        calculate_operation(palette_request("aluminum", 6.0, tool_type="spot drill"))
    clear_profile_cache()
    fixture = Path(__file__).parent / "fixtures" / "mill-config" / "mymill_feeds" / "profiles" / "machines" / "mymill.yaml"
    profiles = tmp_path / "mymill_feeds" / "profiles"
    (profiles / "machines").mkdir(parents=True)
    (profiles / "machines" / "mymill.yaml").write_text(fixture.read_text())
    (profiles / "materials").mkdir()
    (profiles / "materials" / "test_alloy.yaml").write_text(
        (DATA / "profiles" / "materials" / "brass.yaml").read_text().replace("name: brass", "name: test_alloy"))
    monkeypatch.setenv("FUSION_CAM_CONFIG_ROOT", str(tmp_path))
    try:
        with pytest.raises(ValueError, match="the drill feed table has no HSS drill feed for test_alloy"):
            calculate_operation(palette_request("test_alloy", 6.0))
    finally:
        clear_profile_cache()
