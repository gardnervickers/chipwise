"""Drill feeds per revolution come from RedLine's drill tables by diameter, material and drill material."""
import copy
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace

import pytest
import yaml

from mymill_feeds.calculator import calculate, resolve_defaults
from mymill_feeds.drill_feeds import MissingDrillFeed, generic_drill_feed, slowed_feed_reason
from mymill_feeds.models import Range, ToolMaterialOverride, ToolProfile
from mymill_feeds.panel_cli import calculate_operation
from mymill_feeds.profiles import clear_profile_cache, load_machine_profile, load_material_profile, load_strategy_profile

DATA = Path(__file__).parent.parent / "mymill_feeds"
SPEEDS = yaml.safe_load((DATA / "data" / "generic_drilling_speeds.yaml").read_text())
IN = 25.4


def drill(diameter, tool_material="hss", flutes=2, family="drill"):
    return ToolProfile(name=f"{diameter:g} mm", family=family, tool_material=tool_material, diameter_mm=diameter,
                       flutes=flutes, stickout_mm=10 * diameter + 20)


def feed(diameter, material, tool_material="hss", flutes=2):
    return generic_drill_feed(drill(diameter, tool_material, flutes), material)


def per_rev(low_ipr, high_ipr=None):
    """Two-lip feed per revolution in mm for a table value in inches per revolution."""
    high_ipr = low_ipr if high_ipr is None else high_ipr
    return (pytest.approx(low_ipr * IN), pytest.approx(high_ipr * IN))


def as_pair(result):
    return (result.feed_per_rev_mm.minimum, result.feed_per_rev_mm.maximum)


@pytest.mark.parametrize("diameter,band,ipr", [
    (1.5875, "1/16-1/8 in", (0.0010, 0.0030)),  # 1/16 in, the band's first size
    (3.175, "1/16-1/8 in", (0.0010, 0.0030)),  # 1/8 in belongs to the band it ends
    (3.2, "1/8-1/4 in", (0.0030, 0.0070)),
    (6.35, "1/8-1/4 in", (0.0030, 0.0070)),
    (6.36, "1/4-1/2 in", (0.0050, 0.0090)),
    (12.7, "1/4-1/2 in", (0.0050, 0.0090)),
    (19.05, "1/2-3/4 in", (0.0080, 0.0140)),
    (25.4, "3/4-1 in", (0.0110, 0.0170)),
    (26.0, "over 1 in", (0.0150, 0.0250)),
])
def test_hss_feed_is_the_diameters_band_from_medium_to_heavy_in_low_carbon_steel(diameter, band, ipr):
    result = feed(diameter, "steel_1018")
    assert as_pair(result) == per_rev(*ipr)
    assert f"{band} band, medium to heavy" in result.description
    assert result.reference == "https://www.redlinetools.com/customer/docs/RedLineToolsDrillsTechInfo.pdf"


def test_hss_feed_takes_one_rate_where_redline_gives_one():
    result = feed(6.35, "steel_4140")
    assert as_pair(result) == per_rev(0.0030, 0.0050)
    assert result.description.endswith("1/8-1/4 in band, medium")
    assert result.text() == ("0.076-0.127 mm/rev (RedLine's HSS drill feeds for a 6.35 mm drill in steel_4140, "
                             "1/8-1/4 in band, medium)")


def test_hss_drill_below_one_sixteenth_scales_the_first_band_down():
    result = feed(1.0, "aluminum")
    scale = 1.0 / 1.5875
    assert as_pair(result) == per_rev(0.0010 * scale, 0.0030 * scale)
    assert "1/16-1/8 in band scaled down to the diameter" in result.description


@pytest.mark.parametrize("diameter,material,ipr_per_lip", [
    (6.35, "steel_1018", 0.002),  # printed at 1/4 in
    (12.7, "steel_4140", 0.003),  # printed at 1/2 in
    (9.525, "steel_1018", 0.003),  # 3/8 in, halfway between 1/4 and 1/2 in
    (1.5875, "steel_1018", 0.0005),  # 1/16 in, half the 1/8 in feed
    (19.05, "aluminum", 0.005),  # non-ferrous rows stop at 1/2 in and hold
    (25.4, "aluminum", 0.005),
    (30.0, "cast_iron", 0.012),  # past 1 in holds
])
def test_carbide_feed_per_lip_is_interpolated_by_diameter(diameter, material, ipr_per_lip):
    result = feed(diameter, material, "carbide")
    assert result.feed_per_rev_mm.is_fixed
    assert result.feed_per_rev_mm.minimum == pytest.approx(ipr_per_lip * IN * 2)
    assert result.description == f"RedLine's general-purpose carbide drill feed for a {diameter:g} mm drill in {material}"


def test_feed_per_rev_scales_with_the_lip_count():
    two, three = feed(10.0, "steel_1018", "carbide"), feed(10.0, "steel_1018", "carbide", flutes=3)
    assert three.feed_per_rev_mm.minimum == pytest.approx(two.feed_per_rev_mm.minimum * 1.5)
    assert feed(10.0, "aluminum", flutes=3).feed_per_rev_mm.maximum == pytest.approx(
        feed(10.0, "aluminum").feed_per_rev_mm.maximum * 1.5)


def test_every_drilling_speed_row_has_a_feed_row():
    for material, row in SPEEDS["materials"].items():
        for tool_material in row:
            generic_drill_feed(drill(6.0, tool_material), material)


@pytest.mark.parametrize("tool,material,reason", [
    (drill(3.0, family="spot_drill"), "aluminum", "covers twist drills, not spot_drill"),
    (drill(6.0), "aluminum_cast_high_silicon", "no generic drill feed for aluminum_cast_high_silicon with hss drills"),
    (drill(6.0, "cobalt"), "aluminum", "no generic drill feed for aluminum with cobalt drills"),
])
def test_tools_and_materials_without_a_table_are_refused(tool, material, reason):
    with pytest.raises(MissingDrillFeed, match=reason):
        generic_drill_feed(tool, material)


def test_calculate_takes_its_drill_feed_from_the_table_and_says_so():
    machine, strategy = load_machine_profile("mymill"), load_strategy_profile("standard")
    tool, material = drill(6.35), load_material_profile("steel_1018")
    defaults = resolve_defaults(machine, tool, material, strategy)
    assert defaults["chipload"].input_source == "drill_feed_table"
    assert defaults["chipload"].base_range.minimum == pytest.approx(0.0030 * IN)
    assert defaults["chipload"].summary.startswith("drill feed table steel_1018/hss")
    outcome = calculate(machine, tool, material, strategy, doc_mm=Range.fixed(12.0), woc_mm=Range.fixed(6.35),
                        restarts=8)
    assert outcome.result is not None
    assert ("Drill feed from 0.076-0.178 mm/rev (RedLine's HSS drill feeds for a 6.35 mm drill in steel_1018, "
            "1/8-1/4 in band, medium to heavy).") in outcome.warnings
    # An exact tool override replaces the table.
    override = replace(tool, material_overrides={"steel_1018": ToolMaterialOverride(chipload_mm=Range(0.05, 0.06))})
    assert resolve_defaults(machine, override, material, strategy)["chipload"].input_source == "profile"


def test_calculate_slows_a_heavy_drill_below_its_table_feed_and_says_why():
    machine, strategy = load_machine_profile("mymill"), load_strategy_profile("standard")
    outcome = calculate(machine, drill(10.0), load_material_profile("aluminum"), strategy,
                        doc_mm=Range.fixed(20.0), woc_mm=Range.fixed(10.0), restarts=8)
    result = outcome.result
    assert result is not None and 0.0467 - 1e-6 <= result.chipload_mm < 0.127
    assert any(warning.startswith(f"Drill feed {result.chipload_mm:.3f} mm/rev is below the 0.127 mm/rev its feed data "
                                  "starts at, to keep within the spindle's torque") for warning in outcome.warnings)


def test_slowed_feed_names_the_limit_that_holds_it():
    def result(**use):
        return SimpleNamespace(constraint_utilization=use, torque_nm=1.8, available_torque_nm=1.83, power_kw=0.75,
                               thrust_force_n=640.0)
    assert slowed_feed_reason(result(torque=1.0, rpm=1.0)) == "to keep within the spindle's torque (1.80 of 1.83 N m)"
    assert slowed_feed_reason(result(power=0.995, torque=0.9)) == "to keep within the spindle's power (0.75 kW)"
    assert slowed_feed_reason(result(thrust=1.0, torque=0.5)) == "to keep within the machine's thrust limit (640 N)"
    assert slowed_feed_reason(result(rpm=1.0)) == "to keep within the machine's limits"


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
