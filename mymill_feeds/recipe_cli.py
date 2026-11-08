from __future__ import annotations

import json
import sys
from dataclasses import asdict
from pathlib import Path
from typing import TYPE_CHECKING, Any

from .calculator import machine_limited_surface_speed, slowed_surface_speed
from .native_calculations import calculate, resolve_defaults
from .native_backend import NativeBackendError
from .fusion_tool_types import DEFAULT_HELIX_ANGLE_DEG, tool_family
from .models import GeometrySource, Range, ToolProfile
from .parallel import default_workers, run_in_order
from .profiles import load_machine_profile, load_material_profile, load_strategy_profile

if TYPE_CHECKING:
    import argparse

SCHEMA_VERSION = 1

DEFAULT_MATERIALS = ["aluminum"]
DEFAULT_STRATEGIES = ["adaptive_roughing", "profile_finishing"]


def build_parser() -> argparse.ArgumentParser:
    import argparse  # only the command line needs it; palette runs import this module for its helpers

    parser = argparse.ArgumentParser(
        description="Generate mymill feeds/speeds recipes from exported CAM tool-library data."
    )
    parser.add_argument(
        "--input",
        "-i",
        default="-",
        help="Tool library JSON file. Use '-' to read from stdin.",
    )
    parser.add_argument(
        "--output",
        "-o",
        default="-",
        help="Output recipe JSON file. Use '-' to write to stdout.",
    )
    parser.add_argument("--machine", default="mymill", help="Machine profile name or YAML path.")
    parser.add_argument(
        "--material",
        "--materials",
        action="append",
        default=None,
        help="Material profile name. May be repeated or comma-separated. Defaults to aluminum.",
    )
    parser.add_argument(
        "--strategy",
        "--strategies",
        action="append",
        default=None,
        help="Strategy profile name. May be repeated or comma-separated. Defaults to adaptive_roughing,profile_finishing.",
    )
    parser.add_argument(
        "--default-tool-material",
        default="carbide",
        choices=["carbide", "hss"],
        help="Tool material to use when the library record does not specify one.",
    )
    parser.add_argument(
        "--restarts",
        type=int,
        default=48,
        help="Optimizer restarts per recipe.",
    )
    parser.add_argument(
        "--seed",
        type=int,
        default=0,
        help="Deterministic optimizer seed.",
    )
    parser.add_argument(
        "--max-tools",
        type=int,
        default=None,
        help="Optional limit for quick test runs.",
    )
    parser.add_argument(
        "--workers",
        type=int,
        default=None,
        help="Processes that calculate recipes side by side. Defaults to one per CPU core; 1 calculates them here.",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)

    try:
        library = _read_json(args.input)
        tools, skipped = _extract_tools(library, default_tool_material=args.default_tool_material)
        if args.max_tools is not None:
            tools = tools[: args.max_tools]

        materials = [_load_material(name) for name in _split_csv_args(args.material, DEFAULT_MATERIALS)]
        strategies = [_load_strategy(name) for name in _split_csv_args(args.strategy, DEFAULT_STRATEGIES)]
        machine = load_machine_profile(args.machine)
        recipes = _recipes(
            tools,
            machine=machine,
            materials=materials,
            strategies=strategies,
            seed=args.seed,
            restarts=args.restarts,
            workers=default_workers() if args.workers is None else args.workers,
        )

        payload = {
            "ok": True,
            "schema_version": SCHEMA_VERSION,
            "command": "generate-recipes",
            "machine": asdict(machine),
            "materials": [material.name for material in materials],
            "strategies": [strategy.name for strategy in strategies],
            "envelope_policy": "diameter-scaled defaults from mymill_feeds.recipe_cli",
            "tools": [
                _recipe_payload(indexed_tool, tool_recipes) for indexed_tool, tool_recipes in zip(tools, recipes)
            ],
            "skipped_tools": skipped,
        }
    except (FileNotFoundError, ValueError, json.JSONDecodeError, NativeBackendError) as exc:
        payload = {
            "ok": False,
            "schema_version": SCHEMA_VERSION,
            "command": "generate-recipes",
            "error": {
                "type": type(exc).__name__,
                "message": str(exc),
            },
        }
        _write_json(args.output, payload)
        return 1

    _write_json(args.output, payload)
    return 0 if tools else 1


def _read_json(path: str) -> Any:
    if path == "-":
        return json.loads(sys.stdin.read())
    return json.loads(Path(path).read_text(encoding="utf-8"))


def _write_json(path: str, payload: dict[str, Any]) -> None:
    data = json.dumps(payload, indent=2, sort_keys=True)
    if path == "-":
        print(data)
        return
    Path(path).write_text(f"{data}\n", encoding="utf-8")


def _split_csv_args(values: list[str] | None, default: list[str]) -> list[str]:
    if not values:
        return default
    result: list[str] = []
    for value in values:
        for item in value.split(","):
            item = item.strip()
            if item:
                result.append(item)
    return result or default


def _load_material(name: str):
    material = load_material_profile(name)
    return material


def _load_strategy(name: str):
    strategy = load_strategy_profile(name)
    return strategy


def _extract_tools(library: Any, *, default_tool_material: str) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    records = list(_iter_tool_records(library))
    tools: list[dict[str, Any]] = []
    skipped: list[dict[str, Any]] = []
    for index, record in enumerate(records):
        try:
            tool, warnings = _tool_from_record(record, index=index, default_tool_material=default_tool_material)
        except ValueError as exc:
            skipped.append(
                {
                    "source_index": index,
                    "reason": str(exc),
                    "label": _record_label(record) if isinstance(record, dict) else "",
                }
            )
            continue
        tools.append(
            {
                "source_index": index,
                "source_label": _record_label(record),
                "tool": tool,
                "warnings": warnings,
            }
        )
    return tools, skipped


def _iter_tool_records(value: Any) -> list[dict[str, Any]]:
    if isinstance(value, list):
        records: list[dict[str, Any]] = []
        for item in value:
            records.extend(_iter_tool_records(item))
        return records
    if not isinstance(value, dict):
        return []

    if _looks_like_tool_record(value):
        return [value]

    for key in ("data", "tools", "items", "children"):
        child = value.get(key)
        if isinstance(child, dict):
            if key == "tools" and all(isinstance(item, dict) for item in child.values()):
                return list(child.values())
            nested: list[dict[str, Any]] = []
            for item in child.values():
                nested.extend(_iter_tool_records(item))
            if nested:
                return nested
        if isinstance(child, list):
            nested = []
            for item in child:
                nested.extend(_iter_tool_records(item))
            if nested:
                return nested

    return []


def _looks_like_tool_record(record: dict[str, Any]) -> bool:
    diameter = _first_number(record, ("diameter_mm", "diameter", "DC", "tool_diameter"))
    flutes = _first_number(record, ("flutes", "number_of_flutes", "NOF", "flute_count"))
    has_type = bool(_first_string(record, ("type", "tool_type", "family")))
    has_geometry = isinstance(record.get("geometry"), dict)
    return (diameter is not None and (flutes is not None or has_type)) or (has_type and has_geometry)


def _tool_from_record(
    record: dict[str, Any],
    *,
    index: int,
    default_tool_material: str,
    calculate_as: str | None = None,
) -> tuple[ToolProfile, list[str]]:
    """A ToolProfile from a Fusion (or catalog) tool record, and the assumptions made.

    The family comes from the record's type through FUSION_TOOL_TYPES, so a
    type with no load model raises UnmodeledToolType. calculate_as names the
    type to calculate the tool as instead, for a caller with its own model of
    the tool's engagement.
    """
    warnings: list[str] = []
    # The type decides the load model: refuse one without a model before reading its geometry.
    tool_type = calculate_as or _first_string(record, ("type", "tool_type", "family"))
    tool_family(tool_type)
    unit_scale = _unit_scale(record)
    sources: dict[str, GeometrySource] = {}

    def geometry(name, aliases, *, angle=False):
        located = _located_value(record, aliases)
        if located is None or located[2] is None:
            return None
        path, alias, raw = located
        if isinstance(raw, bool):
            raise ValueError(f"{name} must be numeric")
        try:
            value = float(raw)
        except (TypeError, ValueError) as exc:
            raise ValueError(f"{name} must be numeric") from exc
        scale = 1.0 if angle or alias.endswith("_mm") else unit_scale
        basis = "legacy_proxy" if name == "stickout_mm" and alias in {"LB", "body_length"} else "explicit"
        sources[name] = GeometrySource(path, basis, "degrees" if angle else ("mm" if scale == 1 else "inches"))
        return value * scale

    diameter_mm = geometry("diameter_mm", ("diameter_mm", "diameter", "DC", "tool_diameter"))
    if diameter_mm is None:
        raise ValueError("missing required diameter")
    flutes_value = _first_number(record, ("flutes", "number_of_flutes", "NOF", "flute_count"))
    flutes = max(1, int(flutes_value or 2))
    if flutes_value is None:
        warnings.append("missing flute count; using 2 flutes")

    flute_length_mm = geometry("flute_length_mm", ("flute_length_mm", "flute_length", "LCF", "length_of_cut"))
    stickout_mm = geometry("stickout_mm", ("stickout_mm", "stickout", "length_below_holder", "LB", "body_length"))
    if stickout_mm is None:
        stickout_mm = max(diameter_mm * 3.0, (flute_length_mm or diameter_mm) * 1.5)
        warnings.append(f"missing stickout; using {stickout_mm:.3f} mm estimated stickout")
        sources["stickout_mm"] = GeometrySource("max(3 * diameter, 1.5 * flute_length)", "estimated", "mm")
    elif sources["stickout_mm"].basis == "legacy_proxy":
        warnings.append("stickout uses body length as a legacy proxy; verify actual below-holder reach")

    tool_material, material_was_defaulted = _tool_material(record, default_tool_material)
    if material_was_defaulted:
        warnings.append(f"tool material not specified clearly; using {default_tool_material}")

    corner_radius_mm = geometry("corner_radius_mm", ("corner_radius_mm", "corner_radius", "RE"))
    tip_diameter_mm = geometry("tip_diameter_mm", ("tip_diameter_mm", "tip_diameter", "tip-diameter"))
    # Do not infer included angle from ambiguous TA/SIG fields or tool names.
    included_angle_deg = geometry("included_angle_deg", ("included_angle_deg",), angle=True)
    shank_diameter_mm = geometry("shank_diameter_mm", ("shank_diameter_mm", "shank_diameter", "SFDM"))
    shoulder_length_mm = geometry("shoulder_length_mm", ("shoulder_length_mm", "shoulder_length", "shoulder-length"))
    family = tool_family(tool_type, flutes=flutes, corner_radius_mm=corner_radius_mm)
    ballnose = family == "ball_endmill"
    # Fusion SIG is the drill-point angle, not the flute helix angle.
    helix_angle = geometry("helix_angle_deg", ("helix_angle_deg", "helix_angle"), angle=True)
    if helix_angle is None:
        helix_angle = DEFAULT_HELIX_ANGLE_DEG[family]
        warnings.append(f"missing helix angle; using {helix_angle:g} degrees")
        sources["helix_angle_deg"] = GeometrySource(f"{family} helix default", "default", "degrees")

    tool_number = _optional_int(_first_number(record, ("tool_number", "number", "toolNumber")))
    name = _record_label(record) or f"Imported tool {index + 1}"
    source_id = _first_string(record, ("guid", "id", "product-id", "product_id"))
    tool_id = _slugify(source_id or name or f"imported_tool_{index + 1}")

    return (
        ToolProfile(
            name=name,
            description=_first_string(record, ("description", "comment")) or "",
            tool_material=tool_material,
            diameter_mm=diameter_mm,
            flutes=flutes,
            stickout_mm=stickout_mm,
            flute_length_mm=flute_length_mm,
            helix_angle_deg=float(helix_angle),
            ballnose=ballnose,
            max_deflection_mm=0.0254,
            tool_id=tool_id,
            tool_number=tool_number,
            family=family,
            status="draft",
            manufacturer=_first_string(record, ("manufacturer", "vendor")) or "",
            product_name=_first_string(record, ("product_name", "product-id", "product_id")) or "",
            coating=_first_string(record, ("coating", "TA")) or "",
            source_label=name,
            notes="Imported from CAM tool-library JSON.",
            tags=("imported",),
            corner_radius_mm=corner_radius_mm,
            tip_diameter_mm=tip_diameter_mm,
            included_angle_deg=included_angle_deg,
            shank_diameter_mm=shank_diameter_mm,
            shoulder_length_mm=shoulder_length_mm,
            geometry_sources=sources,
        ),
        warnings,
    )


def _recipes(tools, *, machine, materials, strategies, seed: int, restarts: int, workers: int) -> list[list[dict[str, Any]]]:
    """Each tool's recipes, one per material and strategy in that order.

    Every recipe is its own calculation, so they can run in worker processes side by side.
    """
    tasks = [
        (indexed_tool["tool"], machine, material, strategy, seed, restarts)
        for indexed_tool in tools
        for material in materials
        for strategy in strategies
    ]
    results = iter(run_in_order(_recipe, tasks, workers))
    return [[next(results) for _ in range(len(materials) * len(strategies))] for _ in tools]


def _recipe(tool: ToolProfile, machine, material, strategy, seed: int, restarts: int) -> dict[str, Any]:
    doc_range, woc_range = _default_envelope(tool, strategy.name)
    if tool.family == "face_mill":
        try:
            resolve_defaults(machine, tool, material, strategy)
        except ValueError as exc:
            return {
                "material": material.name, "strategy": strategy.name,
                "doc_mm": asdict(doc_range), "woc_mm": asdict(woc_range),
                "constraints": None, "defaults": {}, "ok": False,
                "result": None, "fusion_preset": None,
                "error": {"type": "MissingCuttingData", "message": str(exc), "best_attempt": None},
            }
    outcome = calculate(
        machine,
        tool,
        material,
        strategy,
        doc_mm=doc_range,
        woc_mm=woc_range,
        seed=seed,
        restarts=restarts,
    )
    recipe = {
        "material": material.name,
        "strategy": strategy.name,
        "doc_mm": asdict(doc_range),
        "woc_mm": asdict(woc_range),
        "constraints": asdict(outcome.request.constraints),
        "defaults": {name: asdict(resolution) for name, resolution in outcome.defaults.items()},
        "ok": outcome.result is not None,
        "result": outcome.result.as_dict() if outcome.result is not None else None,
        "fusion_preset": None,
        "warnings": list(outcome.warnings),
    }
    if outcome.result is None:
        recipe["error"] = {
            "type": "NoValidCutError",
            "message": outcome.error or "no valid cut found",
            "best_attempt": outcome.best_attempt.as_dict() if outcome.best_attempt is not None else None,
        }
    else:
        recipe["fusion_preset"] = _fusion_preset(tool, material.name, strategy.name, outcome.result)
    return recipe


def _recipe_payload(indexed_tool: dict[str, Any], recipes: list[dict[str, Any]]) -> dict[str, Any]:
    return {
        "source_index": indexed_tool["source_index"],
        "source_label": indexed_tool["source_label"],
        "warnings": indexed_tool["warnings"],
        "tool": asdict(indexed_tool["tool"]),
        "recipes": recipes,
    }


def _default_envelope(tool: ToolProfile, strategy_name: str) -> tuple[Range, Range]:
    diameter = tool.diameter_mm
    axial_limit = min(tool.stickout_mm * 0.75, tool.flute_length_mm or tool.stickout_mm)

    if tool.family in {"drill", "spot_drill"}:
        doc = min(axial_limit, diameter * (2.0 if tool.family == "drill" else 0.35))
        return Range.fixed(max(0.1, doc)), Range.fixed(diameter)

    strategy = strategy_name.lower()
    if strategy == "adaptive_roughing":
        return _doc_range(diameter * 0.5, diameter * 1.5, axial_limit), Range(diameter * 0.08, diameter * 0.2)
    if strategy == "slotting":
        return _doc_range(diameter * 0.2, diameter * 0.6, axial_limit), Range.fixed(diameter)
    if strategy == "profile_finishing":
        return _doc_range(diameter * 0.25, diameter * 1.0, axial_limit), Range(diameter * 0.02, diameter * 0.08)
    if strategy == "pocket_finishing":
        return _doc_range(diameter * 0.25, diameter * 0.75, axial_limit), Range(diameter * 0.03, diameter * 0.1)
    if strategy == "facing":
        return _doc_range(diameter * 0.02, diameter * 0.12, axial_limit), Range(diameter * 0.35, diameter * 0.75)
    return _doc_range(diameter * 0.25, diameter * 0.75, axial_limit), Range(diameter * 0.15, diameter * 0.4)


def _machine_limited_surface_speed(tool: ToolProfile, machine, material, strategy) -> Range | None:
    defaults = resolve_defaults(machine, tool, material, strategy)
    return machine_limited_surface_speed(defaults["surface_speed"].final_range, tool, machine)


def _slowed_surface_speed(tool: ToolProfile, machine, material, strategy) -> Range | None:
    defaults = resolve_defaults(machine, tool, material, strategy)
    return slowed_surface_speed(defaults["surface_speed"].final_range, tool, machine)


def _doc_range(minimum: float, maximum: float, axial_limit: float) -> Range:
    capped_maximum = max(0.1, min(maximum, axial_limit))
    capped_minimum = max(0.05, min(minimum, capped_maximum))
    return Range(capped_minimum, capped_maximum)


def _fusion_preset(tool: ToolProfile, material_name: str, strategy_name: str, result) -> dict[str, Any]:
    return {
        "name": f"mymill {material_name} {strategy_name}",
        "description": (
            f"Generated by mymill_feeds for {tool.name}: "
            f"DOC {result.doc_mm:.3f} mm, WOC {result.woc_mm:.3f} mm."
        ),
        "spindle_speed_rpm": round(result.rpm, 1),
        "cutting_feedrate_mm_min": round(result.feed_mm_min, 1),
        "plunge_feedrate_mm_min": round(result.plunge_mm_min, 1),
        "lead_in_feedrate_mm_min": round(result.feed_mm_min * 0.6, 1),
        "lead_out_feedrate_mm_min": round(result.feed_mm_min * 0.6, 1),
        "ramp_feedrate_mm_min": round(result.plunge_mm_min, 1),
        "doc_mm": round(result.doc_mm, 4),
        "woc_mm": round(result.woc_mm, 4),
        "surface_speed_m_min": round(result.surface_speed_m_min, 4),
        "chipload_mm": round(result.chipload_mm, 5),
        "mrr_cm3_min": round(result.mrr_cm3_min, 4),
        "power_kw": round(result.power_kw, 4),
        "limiting_constraints": result.limiting_constraints,
    }


def _record_label(record: dict[str, Any]) -> str:
    label = _first_string(record, ("name", "description", "comment", "product_name", "product-id", "product_id"))
    if label:
        return label
    post = record.get("post-process") or record.get("postProcess")
    if isinstance(post, dict):
        return str(post.get("comment") or post.get("name") or "")
    return ""


def _tool_material(record: dict[str, Any], default_tool_material: str) -> tuple[str, bool]:
    raw = (_first_string(record, ("tool_material", "BMC", "material", "grade", "GRADE")) or "").lower()
    if "hss" in raw or "high speed steel" in raw:
        return "hss", False
    if "carbide" in raw:
        return "carbide", False
    if raw in {"", "mill generic"}:
        return default_tool_material, True
    return default_tool_material, True


def _unit_scale(record: dict[str, Any]) -> float:
    raw = (_first_string(record, ("unit", "units")) or "").lower()
    if raw in {"in", "inch", "inches"}:
        return 25.4
    return 1.0


def _scaled_required_number(record: dict[str, Any], aliases: tuple[str, ...], *, unit_scale: float, label: str) -> float:
    value = _first_number(record, aliases)
    if value is None:
        raise ValueError(f"missing required {label}")
    return value * unit_scale


def _scaled_optional_number(record: dict[str, Any], aliases: tuple[str, ...], *, unit_scale: float) -> float | None:
    value = _first_number(record, aliases)
    if value is None:
        return None
    return value * unit_scale


def _first_number(record: dict[str, Any], aliases: tuple[str, ...]) -> float | None:
    value = _first_value(record, aliases)
    if value is None or isinstance(value, bool):
        return None
    try:
        return float(value)
    except (TypeError, ValueError):
        return None


def _first_string(record: dict[str, Any], aliases: tuple[str, ...]) -> str | None:
    value = _first_value(record, aliases)
    if value is None:
        return None
    text = str(value).strip()
    return text or None


def _located_value(record: dict[str, Any], aliases: tuple[str, ...]):
    for alias in aliases:
        if alias in record:
            return alias, alias, record[alias]
    for name in ("geometry", "cutter", "post-process", "postProcess", "metadata"):
        container = record.get(name)
        if isinstance(container, dict):
            for alias in aliases:
                if alias in container:
                    return f"{name}.{alias}", alias, container[alias]
    return None


def _first_value(record: dict[str, Any], aliases: tuple[str, ...]) -> Any:
    for alias in aliases:
        if alias in record:
            return record[alias]
    for container_name in ("geometry", "cutter", "post-process", "postProcess", "metadata"):
        container = record.get(container_name)
        if not isinstance(container, dict):
            continue
        for alias in aliases:
            if alias in container:
                return container[alias]
    return None


def _optional_int(value: float | None) -> int | None:
    if value is None:
        return None
    return int(value)


def _slugify(value: str) -> str:
    chars: list[str] = []
    previous_underscore = False
    for char in value.lower():
        if char.isalnum():
            chars.append(char)
            previous_underscore = False
        elif not previous_underscore:
            chars.append("_")
            previous_underscore = True
    return "".join(chars).strip("_") or "imported_tool"


if __name__ == "__main__":
    raise SystemExit(main())
