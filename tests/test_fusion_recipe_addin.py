from __future__ import annotations

import json
import subprocess
from pathlib import Path

from fusion_addins.MymillRecipeGenerator.recipe_runner import (
    MACHINE_OPTIONS,
    MATERIAL_OPTIONS,
    STRATEGY_OPTIONS,
    build_recipe_command,
    operation_parameter_updates,
    parse_csv,
    run_recipe_generator,
    summarize_payload,
    valid_presets,
)


def test_build_recipe_command_uses_headless_generator() -> None:
    command = build_recipe_command(
        repo_root="/repo",
        machine="mymill",
        materials=["aluminum", "brass"],
        strategies=["adaptive_roughing"],
        restarts=16,
        nix_executable="/nix/bin/nix",
    )

    assert command[:4] == ["/nix/bin/nix", "run", ".#mymill-fusion-recipes", "--"]
    assert command.count("--material") == 2
    assert command[-2:] == ["--strategy", "adaptive_roughing"]


def test_parse_csv_defaults_and_trims() -> None:
    assert parse_csv("", ["aluminum"]) == ["aluminum"]
    assert parse_csv(" aluminum, brass ,, ", ["aluminum"]) == ["aluminum", "brass"]


def test_dropdown_option_defaults_are_available() -> None:
    assert MACHINE_OPTIONS[0] == "mymill"
    assert MATERIAL_OPTIONS[0] == "aluminum"
    assert STRATEGY_OPTIONS[0] == "adaptive_roughing"
    assert "profile_finishing" in STRATEGY_OPTIONS


def test_run_recipe_generator_parses_runner_output(tmp_path: Path) -> None:
    def fake_runner(*args, **kwargs):
        payload = {
            "ok": True,
            "tools": [
                {
                    "source_label": "Tool",
                    "recipes": [
                        {
                            "ok": True,
                            "material": "aluminum",
                            "strategy": "adaptive_roughing",
                            "fusion_preset": {
                                "spindle_speed_rpm": 4250,
                                "cutting_feedrate_mm_min": 1200,
                                "plunge_feedrate_mm_min": 200,
                                "doc_mm": 3,
                                "woc_mm": 0.8,
                            },
                        }
                    ],
                }
            ],
            "skipped_tools": [],
        }
        return subprocess.CompletedProcess(args[0], 0, stdout=json.dumps(payload), stderr="")

    result = run_recipe_generator(
        '{"data":[]}',
        repo_root=tmp_path,
        machine="mymill",
        materials=["aluminum"],
        strategies=["adaptive_roughing"],
        runner=fake_runner,
    )

    assert result.returncode == 0
    assert result.payload["ok"] is True
    assert "Generated 1 valid recipes" in summarize_payload(result.payload)


def test_run_recipe_generator_strips_fusion_python_environment(tmp_path: Path, monkeypatch) -> None:
    monkeypatch.setenv("PYTHONHOME", "/fusion/python")
    monkeypatch.setenv("PYTHONPATH", "/fusion/site-packages")
    monkeypatch.setenv("PYTHONEXECUTABLE", "/fusion/python")
    monkeypatch.setenv("__PYVENV_LAUNCHER__", "/fusion/python")
    captured_env = {}

    def fake_runner(*args, **kwargs):
        captured_env.update(kwargs["env"])
        return subprocess.CompletedProcess(args[0], 0, stdout=json.dumps({"ok": True, "tools": []}), stderr="")

    run_recipe_generator(
        '{"data":[]}',
        repo_root=tmp_path,
        runner=fake_runner,
    )

    assert "PYTHONHOME" not in captured_env
    assert "PYTHONPATH" not in captured_env
    assert "PYTHONEXECUTABLE" not in captured_env
    assert "__PYVENV_LAUNCHER__" not in captured_env


def test_operation_parameter_updates_only_targets_existing_parameters() -> None:
    preset = {
        "spindle_speed_rpm": 4250,
        "cutting_feedrate_mm_min": 1200,
        "plunge_feedrate_mm_min": 200,
        "ramp_feedrate_mm_min": 180,
    }

    updates = operation_parameter_updates(
        preset,
        {
            "tool_spindleSpeed",
            "tool_feedCutting",
            "tool_feedPlunge",
        },
    )

    assert updates == {
        "tool_spindleSpeed": "4250 rpm",
        "tool_feedCutting": "1200 mm/min",
        "tool_feedPlunge": "200 mm/min",
    }


def test_valid_presets_flattens_only_successful_recipes() -> None:
    payload = {
        "tools": [
            {
                "source_label": "Tool",
                "recipes": [
                    {"ok": False, "fusion_preset": None},
                    {
                        "ok": True,
                        "fusion_preset": {
                            "spindle_speed_rpm": 4250,
                        },
                    },
                ],
            }
        ]
    }

    presets = valid_presets(payload)

    assert len(presets) == 1
    assert presets[0]["preset"]["spindle_speed_rpm"] == 4250
