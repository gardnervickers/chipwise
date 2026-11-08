from __future__ import annotations

import json
import os
import shutil
import subprocess
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable


DEFAULT_MATERIALS = ["aluminum"]
DEFAULT_STRATEGIES = ["adaptive_roughing", "profile_finishing"]
MACHINE_OPTIONS = ["mymill", "pm728vt", "tormach_770"]
MATERIAL_OPTIONS = [
    "aluminum",
    "a36_hot_rolled",
    "brass",
    "cast_iron",
    "stainless_steel",
    "acetal",
    "machinable_wax",
]
STRATEGY_OPTIONS = [
    "adaptive_roughing",
    "profile_finishing",
    "slotting",
    "pocket_finishing",
    "facing",
    "standard",
]

OPERATION_PARAMETER_MAP = {
    "tool_spindleSpeed": ("spindle_speed_rpm", "rpm"),
    "tool_feedCutting": ("cutting_feedrate_mm_min", "mm/min"),
    "tool_feedPlunge": ("plunge_feedrate_mm_min", "mm/min"),
    "tool_feedRamp": ("ramp_feedrate_mm_min", "mm/min"),
    "tool_feedLeadIn": ("lead_in_feedrate_mm_min", "mm/min"),
    "tool_feedLeadOut": ("lead_out_feedrate_mm_min", "mm/min"),
}


@dataclass(frozen=True)
class RecipeRun:
    payload: dict[str, Any]
    command: list[str]
    stdout: str
    stderr: str
    returncode: int


def repo_root_from_addin(addin_file: str | Path) -> Path:
    return Path(addin_file).resolve().parents[2]


def parse_csv(value: str | None, default: list[str]) -> list[str]:
    if not value or not value.strip():
        return list(default)
    items = [item.strip() for item in value.split(",") if item.strip()]
    return items or list(default)


def find_nix_executable() -> str:
    nix = shutil.which("nix")
    if nix:
        return nix
    for candidate in (
        "/nix/var/nix/profiles/default/bin/nix",
        "/run/current-system/sw/bin/nix",
        "/usr/local/bin/nix",
        "/opt/homebrew/bin/nix",
    ):
        if Path(candidate).exists():
            return candidate
    return "nix"


def build_recipe_command(
    *,
    repo_root: str | Path,
    machine: str,
    materials: list[str],
    strategies: list[str],
    restarts: int,
    nix_executable: str | None = None,
) -> list[str]:
    command = [
        nix_executable or find_nix_executable(),
        "run",
        ".#mymill-fusion-recipes",
        "--",
        "--input",
        "-",
        "--output",
        "-",
        "--machine",
        machine,
        "--restarts",
        str(restarts),
    ]
    for material in materials:
        command.extend(["--material", material])
    for strategy in strategies:
        command.extend(["--strategy", strategy])
    return command


def run_recipe_generator(
    tool_library_json: str,
    *,
    repo_root: str | Path,
    machine: str = "mymill",
    materials: list[str] | None = None,
    strategies: list[str] | None = None,
    restarts: int = 48,
    timeout_seconds: int = 120,
    runner: Callable[..., subprocess.CompletedProcess[str]] = subprocess.run,
) -> RecipeRun:
    json.loads(tool_library_json)
    repo = Path(repo_root)
    command = build_recipe_command(
        repo_root=repo,
        machine=machine,
        materials=materials or DEFAULT_MATERIALS,
        strategies=strategies or DEFAULT_STRATEGIES,
        restarts=restarts,
    )
    env = os.environ.copy()
    config = {}
    local_config = repo / "fusion_addins" / "MymillRecipeGenerator" / "runtime.json"
    if local_config.is_file():
        config = json.loads(local_config.read_text())
        repo = Path(config.get("repo", repo))
        if config.get("config_root"):
            env["FUSION_CAM_CONFIG_ROOT"] = config["config_root"]
    env["FUSION_CAM_FEEDS_BACKEND"] = "rust"
    env["FUSION_CAM_FEEDS_NATIVE"] = config.get("native", str(repo / "target/release/chipwise-feeds-native"))
    env.pop("FUSION_CAM_FEEDS_NATIVE_SHA256", None)
    if config.get("native_sha256"):
        env["FUSION_CAM_FEEDS_NATIVE_SHA256"] = config["native_sha256"]
    if config.get("python"):
        command = [config["python"], "-m", "mymill_feeds.recipe_cli", *command[4:]]
    for key in (
        "PYTHONHOME",
        "PYTHONPATH",
        "PYTHONEXECUTABLE",
        "__PYVENV_LAUNCHER__",
    ):
        env.pop(key, None)
    if config.get("python"):
        env["PYTHONPATH"] = str(repo.resolve())
    env["PATH"] = ":".join(
        item
        for item in (
            "/nix/var/nix/profiles/default/bin",
            "/run/current-system/sw/bin",
            env.get("PATH", ""),
        )
        if item
    )
    completed = runner(
        command,
        cwd=str(repo),
        input=tool_library_json,
        text=True,
        capture_output=True,
        timeout=timeout_seconds,
        env=env,
    )
    payload = _parse_payload(completed.stdout)
    return RecipeRun(
        payload=payload,
        command=command,
        stdout=completed.stdout,
        stderr=completed.stderr,
        returncode=completed.returncode,
    )


def write_preview(payload: dict[str, Any], output_path: str | Path) -> Path:
    path = Path(output_path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return path


MAX_SKIPPED_LINES = 5


def summarize_payload(payload: dict[str, Any], *, max_lines: int = 12) -> str:
    if not payload.get("ok"):
        error = payload.get("error", {})
        return f"Recipe generation failed: {error.get('message', 'unknown error')}"

    tools = payload.get("tools", [])
    skipped = payload.get("skipped_tools", [])
    recipes = [recipe for tool in tools for recipe in tool.get("recipes", [])]
    valid_recipes = [recipe for recipe in recipes if recipe.get("ok")]
    lines = [
        f"Generated {len(valid_recipes)} valid recipes for {len(tools)} tools.",
        f"Skipped tools: {len(skipped)}",
    ]
    # Each skipped tool says why, such as a tool type with no load model.
    for item in skipped[:MAX_SKIPPED_LINES]:
        label = item.get("label") or f"Tool {item.get('source_index', '?')}"
        lines.append(f"  {label}: {item.get('reason', 'no reason given')}")
    if len(skipped) > MAX_SKIPPED_LINES:
        lines.append(f"  and {len(skipped) - MAX_SKIPPED_LINES} more")
    for tool in tools:
        label = tool.get("source_label") or tool.get("tool", {}).get("name") or "Unnamed tool"
        for recipe in tool.get("recipes", []):
            if not recipe.get("ok"):
                continue
            preset = recipe.get("fusion_preset", {})
            lines.append(
                "{label}: {material}/{strategy} - S{rpm:.0f}, F{feed:.0f}, plunge {plunge:.0f}, DOC {doc:.3f}, WOC {woc:.3f}".format(
                    label=label,
                    material=recipe.get("material", ""),
                    strategy=recipe.get("strategy", ""),
                    rpm=float(preset.get("spindle_speed_rpm", 0.0)),
                    feed=float(preset.get("cutting_feedrate_mm_min", 0.0)),
                    plunge=float(preset.get("plunge_feedrate_mm_min", 0.0)),
                    doc=float(preset.get("doc_mm", 0.0)),
                    woc=float(preset.get("woc_mm", 0.0)),
                )
            )
            for warning in recipe.get("warnings", []):
                lines.append(f"  note: {warning}")
            if len(lines) >= max_lines:
                lines.append("...")
                return "\n".join(lines)
    return "\n".join(lines)


def valid_presets(payload: dict[str, Any]) -> list[dict[str, Any]]:
    presets: list[dict[str, Any]] = []
    for tool in payload.get("tools", []):
        for recipe in tool.get("recipes", []):
            if recipe.get("ok") and recipe.get("fusion_preset"):
                presets.append(
                    {
                        "tool": tool,
                        "recipe": recipe,
                        "preset": recipe["fusion_preset"],
                    }
                )
    return presets


def operation_parameter_updates(
    preset: dict[str, Any],
    available_parameter_names: set[str],
) -> dict[str, str]:
    updates: dict[str, str] = {}
    for parameter_name, (preset_key, unit) in OPERATION_PARAMETER_MAP.items():
        if parameter_name not in available_parameter_names:
            continue
        if preset_key not in preset:
            continue
        updates[parameter_name] = f"{float(preset[preset_key]):.6g} {unit}"
    return updates


def _parse_payload(stdout: str) -> dict[str, Any]:
    if not stdout.strip():
        return {
            "ok": False,
            "error": {
                "message": "mymill-fusion-recipes produced no output",
            },
        }
    try:
        return json.loads(stdout)
    except json.JSONDecodeError as exc:
        return {
            "ok": False,
            "error": {
                "message": f"mymill-fusion-recipes returned invalid JSON: {exc}",
            },
            "raw_stdout": stdout,
        }
