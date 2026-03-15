from __future__ import annotations

import json
from dataclasses import replace

from mymill_feeds.cli import main
from mymill_feeds.engine import recommend_cut
from mymill_feeds.models import CutConstraints, RecommendationRequest, Range
from mymill_feeds.profiles import (
    default_constraints,
    default_machine_calibration_path,
    default_machine_ini_path,
    load_tool_database,
    load_tool_family_profile,
    load_machine_profile,
    load_machine_profile_from_ini,
    load_material_profile,
    load_strategy_profile,
    load_tool_profile,
    parse_tool_table,
    resolve_tool_by_id,
    resolve_tool_by_number,
)


def test_parse_tool_table_returns_known_live_tool() -> None:
    entries = parse_tool_table("/Users/gardnervickers/src/github.com/gardnervickers/mymill/tool.tbl")

    tool_22 = next(entry for entry in entries if entry.tool_number == 22)

    assert tool_22.diameter_mm == 6.35
    assert "Speed Tiger" in tool_22.label


def test_load_tool_database_returns_seeded_tool() -> None:
    tools = load_tool_database("/Users/gardnervickers/src/github.com/gardnervickers/mymill/mymill_feeds/data/tools.yaml")

    tool = tools["speed_tiger_1_4_3fl"]

    assert tool.tool_id == "speed_tiger_1_4_3fl"
    assert tool.tool_number == 22
    assert tool.family == "flat_endmill"
    assert tool.status == "trusted"
    assert tool.manufacturer == "Speed Tiger"
    assert tool.diameter_mm == 6.35
    assert tool.flutes == 3


def test_ini_and_calibration_merge_machine_limits() -> None:
    machine = load_machine_profile_from_ini(default_machine_ini_path(), default_machine_calibration_path())

    assert machine.name == "mymill"
    assert machine.max_rpm == 4250
    assert machine.max_feed_mm_min == 6000
    assert machine.spindle_power_kw == 0.746
    assert machine.peak_torque_rpm == 3500
    assert machine.power_scale == 0.9
    assert machine.torque_scale == 0.9


def test_load_mymill_machine_profile_from_yaml() -> None:
    machine = load_machine_profile("mymill")

    assert machine.name == "mymill"
    assert machine.max_rpm == 4250
    assert machine.max_feed_mm_min == 6000
    assert machine.spindle_power_kw == 0.746
    assert machine.peak_torque_rpm == 3500
    assert machine.power_scale == 0.9
    assert machine.torque_scale == 0.9


def test_load_strategy_profile_from_yaml() -> None:
    strategy = load_strategy_profile("adaptive_roughing")

    assert strategy.name == "adaptive_roughing"
    assert strategy.adaptive is True
    assert strategy.chipload_scale == 1.1
    assert strategy.plunge_rate_scale == 0.6


def test_load_tool_family_profile_from_yaml() -> None:
    family = load_tool_family_profile("ball_endmill")

    assert family.name == "ball_endmill"
    assert family.ballnose is True
    assert family.material_adjustments["aluminum"].chipload_scale == 0.75


def test_resolve_tool_by_id_uses_yaml_database() -> None:
    tool = resolve_tool_by_id("speed_tiger_1_4_3fl")

    assert tool.tool_id == "speed_tiger_1_4_3fl"
    assert tool.tool_number == 22
    assert tool.diameter_mm == 6.35
    assert tool.flutes == 3
    assert tool.family == "flat_endmill"
    assert tool.tool_material == "carbide"
    assert "aluminum" in tool.material_overrides


def test_resolve_tool_by_number_uses_yaml_database_first() -> None:
    tool = resolve_tool_by_number(22)

    assert tool.tool_id == "speed_tiger_1_4_3fl"
    assert tool.tool_number == 22


def test_recommend_cut_with_derating_reduces_mrr() -> None:
    tool = load_tool_profile("hss_3_8_3fl")
    material = load_material_profile("aluminum")
    machine_raw = replace(
        load_machine_profile("tormach_770"),
        power_scale=1.0,
        torque_scale=1.0,
        surface_speed_scale=1.0,
        chipload_scale=1.0,
    )
    machine_balanced = load_machine_profile("tormach_770")
    constraints = CutConstraints(
        doc_mm=Range(2.0, 8.0),
        woc_mm=Range(3.0, 9.525),
        surface_speed_m_min=Range(60.0, 182.88),
        chipload_mm=Range(0.02, 0.05842),
        adaptive=False,
        max_deflection_mm=tool.max_deflection_mm,
    )

    raw_result = recommend_cut(
        RecommendationRequest(
            machine=machine_raw,
            tool=tool,
            material=material,
            constraints=constraints,
            seed=7,
            restarts=24,
        )
    )
    balanced_result = recommend_cut(
        RecommendationRequest(
            machine=machine_balanced,
            tool=tool,
            material=material,
            constraints=constraints,
            seed=7,
            restarts=24,
        )
    )

    assert raw_result.valid
    assert balanced_result.valid
    assert balanced_result.mrr_cm3_min <= raw_result.mrr_cm3_min


def test_family_adjustments_modify_generic_defaults() -> None:
    machine = load_machine_profile("mymill")
    material = load_material_profile("aluminum")
    tool = resolve_tool_by_id("ball_1_4_purple")

    surface_speed, chipload = default_constraints(machine, tool, material)

    assert tool.family == "ball_endmill"
    assert surface_speed.maximum < 700.0
    assert chipload.maximum < 0.06


def test_strategy_changes_adaptive_behavior_and_plunge() -> None:
    machine = load_machine_profile("mymill")
    tool = resolve_tool_by_id("speed_tiger_1_4_3fl")
    material = load_material_profile("aluminum")
    standard = load_strategy_profile("standard")
    adaptive = load_strategy_profile("adaptive_roughing")

    base_request = RecommendationRequest(
        machine=machine,
        tool=tool,
        material=material,
        constraints=CutConstraints(
            doc_mm=Range.fixed(6.0),
            woc_mm=Range.fixed(1.0),
            surface_speed_m_min=Range.fixed(70.0),
            chipload_mm=Range.fixed(0.025),
            adaptive=standard.adaptive,
            plunge_rate_scale=standard.plunge_rate_scale,
            max_deflection_mm=tool.max_deflection_mm,
        ),
        strategy=standard,
    )
    adaptive_request = RecommendationRequest(
        machine=machine,
        tool=tool,
        material=material,
        constraints=CutConstraints(
            doc_mm=Range.fixed(6.0),
            woc_mm=Range.fixed(1.0),
            surface_speed_m_min=Range.fixed(70.0),
            chipload_mm=Range.fixed(0.025),
            adaptive=adaptive.adaptive,
            plunge_rate_scale=adaptive.plunge_rate_scale,
            max_deflection_mm=tool.max_deflection_mm,
        ),
        strategy=adaptive,
    )

    standard_result = recommend_cut(base_request)
    adaptive_result = recommend_cut(adaptive_request)

    assert standard_result.valid
    assert adaptive_result.valid
    assert adaptive_result.feed_mm_min > standard_result.feed_mm_min
    assert adaptive_result.plunge_mm_min < standard_result.plunge_mm_min


def test_cli_list_tools_includes_live_tool(capsys) -> None:
    exit_code = main(["list-tools"])
    captured = capsys.readouterr()

    assert exit_code == 0
    assert "speed_tiger_1_4_3fl" in captured.out
    assert "T22" in captured.out


def test_cli_list_profiles_includes_strategies(capsys) -> None:
    exit_code = main(["list-profiles", "strategies"])
    captured = capsys.readouterr()

    assert exit_code == 0
    assert "adaptive_roughing" in captured.out
    assert "slotting" in captured.out


def test_cli_list_profiles_includes_tool_families(capsys) -> None:
    exit_code = main(["list-profiles", "tool_families"])
    captured = capsys.readouterr()

    assert exit_code == 0
    assert "ball_endmill" in captured.out
    assert "flat_endmill" in captured.out


def test_cli_show_tool_json_for_known_tool_id(capsys) -> None:
    exit_code = main(["show-tool", "--tool-id", "speed_tiger_1_4_3fl", "--json"])
    captured = capsys.readouterr()
    payload = json.loads(captured.out)

    assert exit_code == 0
    assert payload["tool_id"] == "speed_tiger_1_4_3fl"
    assert payload["tool_number"] == 22
    assert payload["family"] == "flat_endmill"
    assert payload["status"] == "trusted"
    assert payload["flutes"] == 3


def test_cli_recommend_by_tool_id_json(capsys) -> None:
    exit_code = main(
        [
            "recommend",
            "--tool-id",
            "speed_tiger_1_4_3fl",
            "--strategy",
            "adaptive_roughing",
            "--material",
            "aluminum",
            "--doc-mm",
            "2.0",
            "--woc-mm",
            "1.0",
            "--json",
        ]
    )
    captured = capsys.readouterr()
    payload = json.loads(captured.out)

    assert exit_code == 0
    assert payload["machine"] == "mymill"
    assert payload["tool_id"] == "speed_tiger_1_4_3fl"
    assert payload["tool_number"] == 22
    assert payload["strategy"] == "adaptive_roughing"
    assert payload["adaptive"] is True
    assert payload["recommendation"]["valid"] is True
    assert "limiting_constraints" in payload["recommendation"]


def test_cli_recommend_missing_metadata_fails_cleanly(capsys) -> None:
    exit_code = main(
        [
            "recommend",
            "--tool-number",
            "1",
            "--material",
            "aluminum",
            "--doc-mm",
            "1.0",
            "--woc-mm",
            "1.0",
        ]
    )
    captured = capsys.readouterr()

    assert exit_code == 1
    assert "missing calculator metadata" in captured.err
