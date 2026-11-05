from __future__ import annotations

import io
import json
import sys
from pathlib import Path
from dataclasses import replace

import pytest

from mymill_feeds.agent_cli import main as agent_main
from mymill_feeds.calculator import calculate
from mymill_feeds.cli import main
from mymill_feeds.engine import evaluate_cut, recommend_cut
from mymill_feeds.models import CutConstraints, RecommendationRequest, Range
from mymill_feeds.recipe_cli import _tool_from_record, main as recipe_main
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
    entries = parse_tool_table(Path(__file__).parent / "fixtures/mill-config/tool.tbl")

    tool_22 = next(entry for entry in entries if entry.tool_number == 22)

    assert tool_22.diameter_mm == 6.35
    assert "Speed Tiger" in tool_22.label


def test_load_tool_database_returns_seeded_tool() -> None:
    tools = load_tool_database(Path(__file__).parent / "fixtures/mill-config/mymill_feeds/data/tools.yaml")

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


def test_load_drill_family_profile_from_yaml() -> None:
    family = load_tool_family_profile("drill")

    assert family.name == "drill"
    assert family.geometry == "drill"
    assert family.ballnose is False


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


def test_absent_tool_number_is_not_resolved() -> None:
    with pytest.raises(FileNotFoundError, match="tool T9999 was not found"):
        resolve_tool_by_number(9999)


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


def test_drill_family_uses_feed_per_revolution_semantics() -> None:
    machine = load_machine_profile("pm728vt")
    tool = resolve_tool_by_id("chicago_latrobe_57723_6mm_drill")
    material = load_material_profile("a36_hot_rolled")
    strategy = load_strategy_profile("standard")

    result = recommend_cut(
        RecommendationRequest(
            machine=machine,
            tool=tool,
            material=material,
            constraints=CutConstraints(
                doc_mm=Range.fixed(10.0),
                woc_mm=Range.fixed(6.0),
                surface_speed_m_min=Range.fixed(16.0221),
                chipload_mm=Range.fixed(0.08235),
                adaptive=strategy.adaptive,
                plunge_rate_scale=strategy.plunge_rate_scale,
                max_deflection_mm=tool.max_deflection_mm,
            ),
            strategy=strategy,
        )
    )

    assert result.valid
    assert abs(result.rpm - 850.0) < 0.1
    assert abs(result.feed_mm_min - 70.0) < 0.1
    assert abs(result.plunge_mm_min - 70.0) < 0.1


def test_a36_hot_rolled_avoids_crawl_feed_for_small_hss_on_pm728vt() -> None:
    machine = load_machine_profile("pm728vt")
    tool = resolve_tool_by_id("hss_1_8_precision_mathews")
    material = load_material_profile("a36_hot_rolled")
    strategy = load_strategy_profile("adaptive_roughing")

    outcome = calculate(
        machine,
        tool,
        material,
        strategy,
        doc_mm=Range.fixed(1.5),
        woc_mm=Range.fixed(0.4),
        seed=7,
        restarts=64,
    )

    # The profile's chipload/speed envelope must reach a non-crawl feed.
    constraints = outcome.request.constraints
    top = evaluate_cut(
        outcome.request,
        surface_speed_m_min=constraints.surface_speed_m_min.maximum,
        chipload_mm=constraints.chipload_mm.maximum,
        woc_mm=0.4,
        doc_mm=1.5,
    )
    assert top.feed_mm_min >= 90.0
    # Roughing holds deflection to 4x the tool's 0.015 mm limit, which this
    # engagement exceeds even at the lowest chipload.
    assert constraints.max_deflection_mm == pytest.approx(4 * 0.015)
    assert outcome.result is None and "deflection_max" in outcome.best_attempt.violations
    # Allowed to deflect, the cut is held only by tool breakage and reaches a non-crawl feed.
    loose = calculate(machine, tool, material, strategy, doc_mm=Range.fixed(1.5), woc_mm=Range.fixed(0.4),
                      max_deflection_mm=1.0, seed=7, restarts=64)
    assert loose.result is not None and loose.result.valid
    assert loose.result.feed_mm_min >= 90.0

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


def test_cli_list_profiles_includes_a36_material(capsys) -> None:
    exit_code = main(["list-profiles", "materials"])
    captured = capsys.readouterr()
    materials = set(captured.out.split())

    assert exit_code == 0
    assert "a36_hot_rolled" in materials
    assert "steel" not in materials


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
            "200",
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


def test_agent_cli_list_tools_returns_json_object(capsys) -> None:
    exit_code = agent_main(["list-tools"])
    captured = capsys.readouterr()
    payload = json.loads(captured.out)

    assert exit_code == 0
    assert payload["ok"] is True
    assert payload["command"] == "list-tools"
    assert any(tool["tool_id"] == "speed_tiger_1_4_3fl" for tool in payload["tools"])


def test_agent_cli_recommend_accepts_json_stdin(capsys, monkeypatch) -> None:
    monkeypatch.setattr(
        sys,
        "stdin",
        io.StringIO(
            json.dumps(
                {
                    "tool_id": "speed_tiger_1_4_3fl",
                    "material": "aluminum",
                    "strategy": "adaptive_roughing",
                    "doc_mm": 2.0,
                    "woc_mm": 1.0,
                }
            )
        ),
    )

    exit_code = agent_main(["recommend", "--input", "-"])
    captured = capsys.readouterr()
    payload = json.loads(captured.out)

    assert exit_code == 0
    assert payload["ok"] is True
    assert payload["command"] == "recommend"
    assert payload["tool"]["tool_id"] == "speed_tiger_1_4_3fl"
    assert payload["strategy"]["name"] == "adaptive_roughing"
    assert payload["constraints"]["doc_mm"]["minimum"] == 2.0
    assert payload["result"]["valid"] is True


def test_agent_cli_recommend_reports_usage_errors_as_json(capsys) -> None:
    exit_code = agent_main(["recommend", "--tool-id", "speed_tiger_1_4_3fl"])
    captured = capsys.readouterr()
    payload = json.loads(captured.out)

    assert exit_code == 1
    assert payload["ok"] is False
    assert payload["error"]["type"] == "ValueError"
    assert "material is required" in payload["error"]["message"]


def test_recipe_cli_generates_presets_from_fusion_style_json(tmp_path: Path) -> None:
    library_path = tmp_path / "fusion-tools.json"
    output_path = tmp_path / "recipes.json"
    library_path.write_text(
        json.dumps(
            {
                "data": [
                    {
                        "description": "Test 1/4in 3 flute carbide flat end mill",
                        "type": "flat end mill",
                        "unit": "inches",
                        "geometry": {
                            "DC": 0.25,
                            "LCF": 0.75,
                            "NOF": 3,
                            "LB": 0.85,
                        },
                        "post-process": {
                            "number": 22,
                            "comment": "T22 test cutter",
                        },
                        "GRADE": "carbide",
                    }
                ]
            }
        ),
        encoding="utf-8",
    )

    exit_code = recipe_main(
        [
            "--input",
            str(library_path),
            "--output",
            str(output_path),
            "--material",
            "aluminum",
            "--strategy",
            "adaptive_roughing",
            "--restarts",
            "8",
        ]
    )
    payload = json.loads(output_path.read_text(encoding="utf-8"))

    assert exit_code == 0
    assert payload["ok"] is True
    assert payload["tools"][0]["tool"]["diameter_mm"] == 6.35
    assert payload["tools"][0]["tool"]["flutes"] == 3
    assert payload["tools"][0]["recipes"][0]["ok"] is True
    assert payload["tools"][0]["recipes"][0]["fusion_preset"]["spindle_speed_rpm"] <= 4250
    assert payload["tools"][0]["recipes"][0]["fusion_preset"]["cutting_feedrate_mm_min"] > 0


def test_recipe_cli_reports_skipped_tools_without_failing_batch(tmp_path: Path) -> None:
    library_path = tmp_path / "fusion-tools.json"
    output_path = tmp_path / "recipes.json"
    library_path.write_text(
        json.dumps(
            {
                "data": [
                    {
                        "description": "Missing diameter cutter",
                        "type": "flat end mill",
                        "geometry": {
                            "NOF": 2,
                        },
                    },
                    {
                        "description": "Metric ball end mill",
                        "type": "ball end mill",
                        "unit": "millimeters",
                        "geometry": {
                            "DC": 3.0,
                            "LCF": 8.0,
                            "NOF": 2,
                            "LB": 12.0,
                        },
                    },
                ]
            }
        ),
        encoding="utf-8",
    )

    exit_code = recipe_main(
        [
            "--input",
            str(library_path),
            "--output",
            str(output_path),
            "--material",
            "aluminum",
            "--strategy",
            "profile_finishing",
            "--restarts",
            "8",
        ]
    )
    payload = json.loads(output_path.read_text(encoding="utf-8"))

    assert exit_code == 0
    assert len(payload["tools"]) == 1
    assert payload["tools"][0]["tool"]["family"] == "ball_endmill"
    assert len(payload["skipped_tools"]) == 1
    assert "diameter" in payload["skipped_tools"][0]["reason"]


@pytest.mark.parametrize("tool_type", ["drill", "flat end mill"])
def test_fusion_bmc_material_and_drill_point_are_imported_correctly(tool_type: str) -> None:
    tool, warnings = _tool_from_record(
        {
            "description": "HSS cutter",
            "type": tool_type,
            "unit": "millimeters",
            "BMC": "hss",
            "GRADE": "Mill Generic",
            "geometry": {"DC": 6.5, "NOF": 2, "LCF": 18, "LB": 25, "SIG": 118},
        },
        index=0,
        default_tool_material="carbide",
    )
    assert tool.tool_material == "hss"
    assert tool.manufacturer == ""
    assert tool.helix_angle_deg == 30.0
    assert not any("tool material" in warning for warning in warnings)
    assert any("missing helix" in warning for warning in warnings)
    request = RecommendationRequest(
        machine=load_machine_profile("mymill"), tool=tool,
        material=load_material_profile("aluminum"),
        constraints=CutConstraints(Range.fixed(1), Range.fixed(6.5), Range.fixed(60), Range.fixed(.05)),
    )
    result = evaluate_cut(request, surface_speed_m_min=60, chipload_mm=.05, woc_mm=6.5, doc_mm=1)
    assert result.power_kw > 0
    assert result.torque_nm > 0
    assert result.cutting_force_n > 0


@pytest.mark.parametrize("helix", [0.0, 45.0])
def test_fusion_explicit_helix_is_preserved(helix: float) -> None:
    tool, warnings = _tool_from_record(
        {"type": "flat end mill", "diameter_mm": 6, "flutes": 2,
         "stickout_mm": 20, "helix_angle_deg": helix, "BMC": "carbide"},
        index=0, default_tool_material="hss",
    )
    assert tool.helix_angle_deg == helix
    assert tool.tool_material == "carbide"
    assert not any("helix" in warning for warning in warnings)


@pytest.mark.parametrize("helix", [-1.0, 90.0, 118.0, float("nan"), float("inf")])
def test_engine_rejects_invalid_helix_angles(helix: float) -> None:
    tool = replace(load_tool_profile("hss_3_8_3fl"), helix_angle_deg=helix)
    request = RecommendationRequest(
        machine=load_machine_profile("mymill"), tool=tool,
        material=load_material_profile("aluminum"),
        constraints=CutConstraints(Range.fixed(1), Range.fixed(1), Range.fixed(60), Range.fixed(.01)),
    )
    result = evaluate_cut(request, surface_speed_m_min=60, chipload_mm=.01, woc_mm=1, doc_mm=1)
    assert not result.valid
    assert "helix_angle" in result.violations
    assert result.power_kw == 0


@pytest.mark.parametrize("unit_power", [-1.0, 0.0, float("nan"), float("inf")])
def test_engine_rejects_nonphysical_unit_power(unit_power: float) -> None:
    request = RecommendationRequest(
        machine=load_machine_profile("mymill"), tool=load_tool_profile("hss_3_8_3fl"),
        material=replace(load_material_profile("aluminum"), unit_power_kw_per_cm3_min=unit_power),
        constraints=CutConstraints(Range.fixed(1), Range.fixed(1), Range.fixed(60), Range.fixed(.01)),
    )
    result = evaluate_cut(request, surface_speed_m_min=60, chipload_mm=.01, woc_mm=1, doc_mm=1)
    assert not result.valid
    assert "unit_power" in result.violations


def _math_review_request() -> RecommendationRequest:
    return RecommendationRequest(
        machine=load_machine_profile("mymill"),
        tool=resolve_tool_by_id("speed_tiger_1_4_3fl"),
        material=load_material_profile("aluminum"),
        constraints=CutConstraints(Range.fixed(2), Range.fixed(1), Range.fixed(70), Range.fixed(.025), adaptive=True),
    )


@pytest.mark.parametrize("name", ["surface_speed_m_min", "chipload_mm", "woc_mm", "doc_mm"])
@pytest.mark.parametrize("value", [-.025, 0, float("nan"), float("inf")])
def test_nonphysical_cut_inputs_are_rejected(name, value):
    from mymill_feeds.engine import NoValidCutError
    request = _math_review_request()
    point = dict(surface_speed_m_min=70, chipload_mm=.025, woc_mm=1, doc_mm=2)
    point[name] = value
    assert not evaluate_cut(request, **point).valid
    request = replace(request, constraints=replace(request.constraints, **{name: Range.fixed(value)}))
    with pytest.raises(NoValidCutError, match="invalid input"):
        recommend_cut(request)


@pytest.mark.parametrize("group,name", [
    ("tool", "diameter_mm"), ("tool", "stickout_mm"), ("tool", "flutes"),
    ("tool", "modulus_gpa"), ("tool", "flute_length_mm"),
    ("machine", "peak_torque_rpm"), ("machine", "max_feed_mm_min"),
    ("machine", "power_scale"), ("constraints", "max_deflection_mm"),
])
@pytest.mark.parametrize("value", [0, -1, float("nan"), float("inf")])
def test_nonphysical_profile_inputs_are_rejected(group, name, value):
    request = _math_review_request()
    request = replace(request, **{group: replace(getattr(request, group), **{name: value})})
    result = evaluate_cut(request, surface_speed_m_min=70, chipload_mm=.025, woc_mm=1, doc_mm=2)
    assert not result.valid
    assert f"{group}.{name}" in result.violations


@pytest.mark.parametrize("ballnose", [False, True])
@pytest.mark.parametrize("boundary", ["min", "max"])
def test_solver_finds_narrow_rpm_feasible_interval_without_random_starts(ballnose, boundary):
    import math
    request = _math_review_request()
    tool = replace(request.tool, ballnose=ballnose)
    diameter = 2 * math.sqrt(2 * (tool.diameter_mm - 2)) if ballnose else tool.diameter_mm
    if boundary == "max":
        speed = request.machine.max_rpm * math.pi * diameter / 1000
        bounds = Range(speed - 1e-6, 200)
    else:
        speed = request.machine.min_rpm * math.pi * diameter / 1000
        bounds = Range(1, speed + 1e-6)
    request = replace(request, tool=tool, restarts=0,
                      constraints=replace(request.constraints, surface_speed_m_min=bounds))
    result = recommend_cut(request)
    assert result.valid
    assert request.machine.min_rpm <= result.rpm <= request.machine.max_rpm
    assert bounds.contains(result.surface_speed_m_min)


def test_deterministic_search_does_not_relax_impossible_rpm_range():
    from mymill_feeds.engine import NoValidCutError
    request = _math_review_request()
    request = replace(request, restarts=0,
                      constraints=replace(request.constraints, surface_speed_m_min=Range(200, 300)))
    with pytest.raises(NoValidCutError):
        recommend_cut(request)
