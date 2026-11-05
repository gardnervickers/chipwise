from __future__ import annotations

import argparse
import json
import sys
from dataclasses import asdict, replace
from pathlib import Path
from typing import Any

from .calculator import calculate
from .models import Range, ToolProfile
from .profiles import (
    default_machine_calibration_path,
    default_tool_database_path,
    default_tool_metadata_path,
    default_tool_table_path,
    list_builtin_profiles,
    list_tool_catalog,
    load_machine_profile,
    load_machine_profile_from_ini,
    load_material_profile,
    load_strategy_profile,
    load_tool_profile,
    resolve_tool_by_id,
    resolve_tool_by_number,
)

SCHEMA_VERSION = 1
PROFILE_KINDS = ["machines", "tools", "materials", "strategies", "tool_families"]


class AgentCliUsageError(ValueError):
    pass


class AgentArgumentParser(argparse.ArgumentParser):
    def error(self, message: str) -> None:
        raise AgentCliUsageError(message)


def build_parser() -> argparse.ArgumentParser:
    parser = AgentArgumentParser(description="Machine-readable feeds and speeds CLI for automation and agents.")
    subparsers = parser.add_subparsers(dest="command", required=True)

    list_parser = subparsers.add_parser("list-profiles", help="List bundled machine/tool/material/strategy/family profiles.")
    list_parser.add_argument(
        "kind",
        choices=[*PROFILE_KINDS, "all"],
        nargs="?",
        default="all",
    )

    list_tools_parser = subparsers.add_parser("list-tools", help="List tools from the YAML tool database.")
    list_tools_parser.add_argument("--tool-database", default=None)

    show_tool_parser = subparsers.add_parser("show-tool", help="Show the resolved calculator definition for one tool.")
    show_tool_group = show_tool_parser.add_mutually_exclusive_group(required=True)
    show_tool_group.add_argument("--tool-id")
    show_tool_group.add_argument("--tool-number", type=int)
    show_tool_parser.add_argument("--tool-database", default=None)
    show_tool_parser.add_argument("--tool-table", default=None)
    show_tool_parser.add_argument("--tool-metadata", default=None)

    recommend_parser = subparsers.add_parser("recommend", help="Recommend feeds and speeds with stable JSON output.")
    recommend_parser.add_argument(
        "--input",
        default=None,
        help="Optional JSON request file. Use '-' to read the request object from stdin. CLI flags override JSON values.",
    )
    recommend_parser.add_argument("--machine", default=None)
    recommend_parser.add_argument("--machine-ini", default=None)
    recommend_parser.add_argument("--machine-calibration", default=None)
    tool_group = recommend_parser.add_mutually_exclusive_group(required=False)
    tool_group.add_argument("--tool", default=None)
    tool_group.add_argument("--tool-id", default=None)
    tool_group.add_argument("--tool-number", type=int, default=None)
    recommend_parser.add_argument("--tool-database", default=None)
    recommend_parser.add_argument("--tool-table", default=None)
    recommend_parser.add_argument("--tool-metadata", default=None)
    recommend_parser.add_argument("--material", default=None)
    recommend_parser.add_argument("--strategy", default=None)
    recommend_parser.add_argument("--doc-mm", type=float, default=None)
    recommend_parser.add_argument("--doc-min-mm", type=float, default=None)
    recommend_parser.add_argument("--doc-max-mm", type=float, default=None)
    recommend_parser.add_argument("--woc-mm", type=float, default=None)
    recommend_parser.add_argument("--woc-min-mm", type=float, default=None)
    recommend_parser.add_argument("--woc-max-mm", type=float, default=None)
    recommend_parser.add_argument("--surface-speed-min-m-min", type=float, default=None)
    recommend_parser.add_argument("--surface-speed-max-m-min", type=float, default=None)
    recommend_parser.add_argument("--chipload-min-mm", type=float, default=None)
    recommend_parser.add_argument("--chipload-max-mm", type=float, default=None)
    recommend_parser.add_argument("--spindle-power-kw", type=float, default=None)
    recommend_parser.add_argument("--peak-torque-rpm", type=float, default=None)
    recommend_parser.add_argument("--max-feed-mm-min", type=float, default=None)
    recommend_parser.add_argument("--min-rpm", type=float, default=None)
    recommend_parser.add_argument("--max-rpm", type=float, default=None)
    recommend_parser.add_argument("--max-deflection-mm", type=float, default=None)
    recommend_parser.add_argument("--adaptive", action="store_true", default=None)
    recommend_parser.add_argument("--workholding-mode", choices=["normal", "gentle", "very_gentle"], default=None)
    recommend_parser.add_argument("--seed", type=int, default=None)
    recommend_parser.add_argument("--restarts", type=int, default=None)
    recommend_parser.add_argument("--max-cusp-height-mm", type=float, default=None)
    recommend_parser.add_argument("--min-relative-tool-life", type=float, default=None,
                                  help="Taylor tool-life floor relative to the speed-range minimum, e.g. 0.5.")
    recommend_parser.add_argument("--pilot-diameter-mm", type=float, default=None,
                                  help="Pilot hole a twist drill opens; its torque and thrust are for the ring outside it.")

    tap_parser = subparsers.add_parser("tap", help="Cutting-tap speed and pitch-synchronized feed.")
    tap_parser.add_argument("--machine", default="mymill")
    tap_parser.add_argument("--material", required=True)
    tap_parser.add_argument("--diameter-mm", type=float, required=True)
    tap_parser.add_argument("--pitch-mm", type=float, required=True)
    tap_parser.add_argument("--tap-drill-mm", type=float, default=None)
    tap_parser.add_argument("--flutes", type=int, default=3)
    tap_parser.add_argument("--chamfer-threads", type=float, default=3.0)
    tap_parser.add_argument("--rpm-cap", type=float, default=None)

    ream_parser = subparsers.add_parser("ream", help="Reaming speed and feed from drilling data.")
    ream_parser.add_argument("--machine", default="mymill")
    ream_parser.add_argument("--material", required=True)
    ream_parser.add_argument("--diameter-mm", type=float, required=True)
    ream_parser.add_argument("--pilot-diameter-mm", type=float, required=True)
    ream_parser.add_argument("--tool-material", default="hss")
    ream_parser.add_argument("--depth-mm", type=float, default=None)

    thread_parser = subparsers.add_parser("thread-mill", help="Helical thread milling feed, speed and radial passes.")
    thread_parser.add_argument("--machine", default="mymill")
    thread_parser.add_argument("--material", required=True)
    thread_parser.add_argument("--strategy", default="standard")
    thread_parser.add_argument("--tool-id", default=None)
    thread_parser.add_argument("--tool-database", default=None)
    thread_parser.add_argument("--tool-diameter-mm", type=float, default=None)
    thread_parser.add_argument("--tool-flutes", type=int, default=None)
    thread_parser.add_argument("--tool-stickout-mm", type=float, default=None)
    thread_parser.add_argument("--tool-material", default="carbide")
    thread_parser.add_argument("--major-diameter-mm", type=float, required=True)
    thread_parser.add_argument("--pitch-mm", type=float, required=True)
    thread_parser.add_argument("--external", action="store_true")
    thread_parser.add_argument("--engaged-length-mm", type=float, default=None)

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    try:
        args = parser.parse_args(argv)
        payload, exit_code = _dispatch(args)
    except AgentCliUsageError as exc:
        payload, exit_code = _error_payload(None, str(exc), error_type="usage"), 2
    except (FileNotFoundError, ValueError) as exc:
        payload, exit_code = _error_payload(None, str(exc), error_type=type(exc).__name__), 1

    print(json.dumps(payload, indent=2, sort_keys=True))
    return exit_code


def _dispatch(args: argparse.Namespace) -> tuple[dict[str, Any], int]:
    if args.command == "list-profiles":
        return _run_list_profiles(args), 0
    if args.command == "list-tools":
        return _run_list_tools(args), 0
    if args.command == "show-tool":
        return _run_show_tool(args), 0
    if args.command == "recommend":
        return _run_recommend(args)
    if args.command in {"tap", "ream", "thread-mill"}:
        return _run_holemaking(args)
    raise AgentCliUsageError(f"unsupported command: {args.command}")


def _run_list_profiles(args: argparse.Namespace) -> dict[str, Any]:
    kinds = PROFILE_KINDS if args.kind == "all" else [args.kind]
    return {
        "ok": True,
        "schema_version": SCHEMA_VERSION,
        "command": "list-profiles",
        "profiles": {kind: list_builtin_profiles(kind) for kind in kinds},
    }


def _run_list_tools(args: argparse.Namespace) -> dict[str, Any]:
    tool_database = args.tool_database or str(default_tool_database_path())
    return {
        "ok": True,
        "schema_version": SCHEMA_VERSION,
        "command": "list-tools",
        "tool_database": tool_database,
        "tools": [entry.as_dict() for entry in list_tool_catalog(tool_database)],
    }


def _run_show_tool(args: argparse.Namespace) -> dict[str, Any]:
    tool = _load_tool_from_selector(args)
    return {
        "ok": True,
        "schema_version": SCHEMA_VERSION,
        "command": "show-tool",
        "tool": asdict(tool),
    }


def _run_recommend(args: argparse.Namespace) -> tuple[dict[str, Any], int]:
    request_payload = _read_request_payload(args.input)
    command_name = "recommend"

    machine = _load_machine_from_sources(args, request_payload)
    tool = _load_tool_from_sources(args, request_payload)
    material_name = _merged_value(args, request_payload, "material")
    if material_name is None:
        raise ValueError("material is required")
    material = load_material_profile(material_name)
    strategy_name = _merged_value(args, request_payload, "strategy", "standard")
    strategy = load_strategy_profile(strategy_name)

    if _merged_value(args, request_payload, "spindle_power_kw") is not None:
        machine = replace(machine, spindle_power_kw=float(_merged_value(args, request_payload, "spindle_power_kw")))
    if _merged_value(args, request_payload, "peak_torque_rpm") is not None:
        machine = replace(machine, peak_torque_rpm=float(_merged_value(args, request_payload, "peak_torque_rpm")))
    if _merged_value(args, request_payload, "max_feed_mm_min") is not None:
        machine = replace(machine, max_feed_mm_min=float(_merged_value(args, request_payload, "max_feed_mm_min")))
    if _merged_value(args, request_payload, "min_rpm") is not None:
        machine = replace(machine, min_rpm=float(_merged_value(args, request_payload, "min_rpm")))
    if _merged_value(args, request_payload, "max_rpm") is not None:
        machine = replace(machine, max_rpm=float(_merged_value(args, request_payload, "max_rpm")))

    outcome = calculate(
        machine,
        tool,
        material,
        strategy,
        doc_mm=_range_value(args, request_payload, "doc_mm", required=True, label="DOC"),
        woc_mm=_range_value(args, request_payload, "woc_mm", required=True, label="WOC"),
        surface_speed=_range_value(args, request_payload, "surface_speed_m_min", label="surface speed"),
        chipload=_range_value(args, request_payload, "chipload_mm", label="chipload"),
        max_deflection_mm=_optional_float(_merged_value(args, request_payload, "max_deflection_mm")),
        seed=int(_merged_value(args, request_payload, "seed", 0)),
        restarts=int(_merged_value(args, request_payload, "restarts", 48)),
        workholding_mode=_merged_value(args, request_payload, "workholding_mode", "normal"),
        max_cusp_height_mm=_optional_float(_merged_value(args, request_payload, "max_cusp_height_mm")),
        min_relative_tool_life=_optional_float(_merged_value(args, request_payload, "min_relative_tool_life")),
        pilot_diameter_mm=_optional_float(_merged_value(args, request_payload, "pilot_diameter_mm")),
    )

    constraints = asdict(outcome.request.constraints)
    payload: dict[str, Any] = {
        "ok": outcome.result is not None,
        "schema_version": SCHEMA_VERSION,
        "command": command_name,
        "machine": asdict(machine),
        "tool": asdict(tool),
        "material": asdict(material),
        "strategy": asdict(strategy),
        "constraints": constraints,
        "defaults": {name: asdict(resolution) for name, resolution in outcome.defaults.items()},
        "result": outcome.result.as_dict() if outcome.result is not None else None,
        "warnings": list(outcome.warnings),
    }

    if outcome.result is None:
        payload["error"] = {
            "type": "NoValidCutError",
            "message": outcome.error or "no valid cut found",
            "best_attempt": outcome.best_attempt.as_dict() if outcome.best_attempt is not None else None,
        }
        return payload, 1

    return payload, 0


def _run_holemaking(args: argparse.Namespace) -> tuple[dict[str, Any], int]:
    from .holemaking import calculate_reaming, calculate_tapping, calculate_thread_milling

    machine = load_machine_profile(args.machine)
    material = load_material_profile(args.material)
    if args.command == "tap":
        result = calculate_tapping(
            machine, material, nominal_diameter_mm=args.diameter_mm, pitch_mm=args.pitch_mm,
            tap_drill_mm=args.tap_drill_mm, tap_flutes=args.flutes, chamfer_threads=args.chamfer_threads,
            rpm_cap=args.rpm_cap,
        )
    elif args.command == "ream":
        result = calculate_reaming(
            machine, material, reamer_diameter_mm=args.diameter_mm, pilot_diameter_mm=args.pilot_diameter_mm,
            tool_material=args.tool_material, depth_mm=args.depth_mm,
        )
    else:
        if args.tool_id:
            tool = resolve_tool_by_id(args.tool_id, args.tool_database or str(default_tool_database_path()))
        elif args.tool_diameter_mm and args.tool_flutes and args.tool_stickout_mm:
            tool = ToolProfile(name="thread mill", tool_material=args.tool_material.lower(),
                               diameter_mm=args.tool_diameter_mm, flutes=args.tool_flutes,
                               stickout_mm=args.tool_stickout_mm)
        else:
            raise ValueError("thread-mill needs --tool-id or --tool-diameter-mm, --tool-flutes and --tool-stickout-mm")
        result = calculate_thread_milling(
            machine, tool, material, load_strategy_profile(args.strategy),
            major_diameter_mm=args.major_diameter_mm, pitch_mm=args.pitch_mm, internal=not args.external,
            engaged_length_mm=args.engaged_length_mm,
        )
    payload = {
        "ok": result.valid,
        "schema_version": SCHEMA_VERSION,
        "command": args.command,
        "machine": machine.name,
        "material": material.name,
        "result": result.as_dict(),
        "warnings": list(result.warnings),
    }
    return payload, 0 if result.valid else 1


def _read_request_payload(input_path: str | None) -> dict[str, Any]:
    if input_path is None:
        return {}
    if input_path == "-":
        raw = sys.stdin.read()
    else:
        raw = Path(input_path).read_text(encoding="utf-8")
    payload = json.loads(raw)
    if not isinstance(payload, dict):
        raise ValueError("request JSON must be an object")
    return payload


def _error_payload(command: str | None, message: str, *, error_type: str) -> dict[str, Any]:
    return {
        "ok": False,
        "schema_version": SCHEMA_VERSION,
        "command": command,
        "error": {
            "type": error_type,
            "message": message,
        },
    }


def _load_machine_from_sources(args: argparse.Namespace, payload: dict[str, Any]):
    machine_ini = _merged_value(args, payload, "machine_ini")
    if machine_ini is not None:
        calibration_path = _merged_value(
            args,
            payload,
            "machine_calibration",
            str(default_machine_calibration_path()),
        )
        return load_machine_profile_from_ini(machine_ini, calibration_path)
    return load_machine_profile(_merged_value(args, payload, "machine", "mymill"))


def _load_tool_from_sources(args: argparse.Namespace, payload: dict[str, Any]) -> ToolProfile:
    tool_database = _merged_value(args, payload, "tool_database", str(default_tool_database_path()))
    tool_table = _merged_value(args, payload, "tool_table", str(default_tool_table_path()))
    tool_metadata = _merged_value(args, payload, "tool_metadata", str(default_tool_metadata_path()))
    tool_id = _merged_value(args, payload, "tool_id")
    tool_number = _merged_value(args, payload, "tool_number")
    tool_profile = _merged_value(args, payload, "tool")

    selectors = [tool_id is not None, tool_number is not None, tool_profile is not None]
    if sum(selectors) != 1:
        raise ValueError("exactly one of tool, tool_id, or tool_number is required")
    if tool_id is not None:
        return resolve_tool_by_id(tool_id, tool_database)
    if tool_number is not None:
        return resolve_tool_by_number(int(tool_number), tool_table, tool_metadata, tool_database_path=tool_database)
    return load_tool_profile(str(tool_profile))


def _load_tool_from_selector(args: argparse.Namespace) -> ToolProfile:
    tool_database = args.tool_database or str(default_tool_database_path())
    tool_table = args.tool_table or str(default_tool_table_path())
    tool_metadata = args.tool_metadata or str(default_tool_metadata_path())
    if args.tool_id:
        return resolve_tool_by_id(args.tool_id, tool_database)
    if args.tool_number is not None:
        return resolve_tool_by_number(args.tool_number, tool_table, tool_metadata, tool_database_path=tool_database)
    raise ValueError("exactly one of --tool-id or --tool-number is required")


def _merged_value(args: argparse.Namespace, payload: dict[str, Any], key: str, default: Any = None) -> Any:
    cli_value = getattr(args, key, None)
    if cli_value is not None:
        return cli_value
    if key in payload and payload[key] is not None:
        return payload[key]
    return default


def _range_value(
    args: argparse.Namespace,
    payload: dict[str, Any],
    field: str,
    *,
    required: bool = False,
    label: str,
) -> Range | None:
    fixed_key, minimum_key, maximum_key = _range_keys(field)
    fixed = _merged_value(args, payload, fixed_key) if fixed_key is not None else None
    minimum = _merged_value(args, payload, minimum_key)
    maximum = _merged_value(args, payload, maximum_key)

    if fixed is None and field in payload and isinstance(payload[field], dict):
        range_payload = payload[field]
        if "value" in range_payload:
            fixed = range_payload["value"]
        elif "fixed" in range_payload:
            fixed = range_payload["fixed"]
        else:
            minimum = range_payload.get("min", minimum)
            maximum = range_payload.get("max", maximum)
    elif fixed is None and field in payload and isinstance(payload[field], (int, float)):
        fixed = payload[field]

    if fixed is not None:
        return Range.fixed(float(fixed))
    if minimum is not None and maximum is not None:
        return Range(float(minimum), float(maximum))
    if required:
        raise ValueError(f"{label} requires either a fixed value or both min and max values")
    return None


def _range_keys(field: str) -> tuple[str | None, str, str]:
    if field in {"doc_mm", "woc_mm"}:
        prefix = field[:-3]
        return field, f"{prefix}_min_mm", f"{prefix}_max_mm"
    if field == "surface_speed_m_min":
        return None, "surface_speed_min_m_min", "surface_speed_max_m_min"
    if field == "chipload_mm":
        return None, "chipload_min_mm", "chipload_max_mm"
    raise ValueError(f"unsupported range field: {field}")


def _optional_float(value: Any) -> float | None:
    if value is None:
        return None
    return float(value)


if __name__ == "__main__":
    raise SystemExit(main())
