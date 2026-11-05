from __future__ import annotations

import argparse
import json
import sys
from dataclasses import asdict, replace

from .calibration import DEFAULT_DRIVE_EFFICIENCY, calibrate_deflection, calibrate_power, deflection_report, power_report
from .engine import NoValidCutError, recommend_cut
from .models import CutConstraints, RecommendationRequest, Range, ToolProfile
from .profiles import (
    builtin_override_notes,
    config_root,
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


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Local feeds and speeds calculator for mymill.")
    subparsers = parser.add_subparsers(dest="command", required=True)

    list_parser = subparsers.add_parser("list-profiles", help="List bundled machine/tool/material/strategy/family profiles.")
    list_parser.add_argument(
        "kind",
        choices=["machines", "tools", "materials", "strategies", "tool_families", "all"],
        nargs="?",
        default="all",
    )

    list_tools_parser = subparsers.add_parser("list-tools", help="List tools from the YAML tool database.")
    list_tools_parser.add_argument("--tool-database", default=str(default_tool_database_path()))
    list_tools_parser.add_argument("--json", action="store_true", help="Emit JSON instead of human-readable output.")

    show_tool_parser = subparsers.add_parser("show-tool", help="Show the resolved calculator definition for one tool.")
    show_tool_group = show_tool_parser.add_mutually_exclusive_group(required=True)
    show_tool_group.add_argument("--tool-id", help="Tool ID from the YAML tool database.")
    show_tool_group.add_argument("--tool-number", type=int, help="Convenience lookup by tool number.")
    show_tool_parser.add_argument("--tool-database", default=str(default_tool_database_path()))
    show_tool_parser.add_argument("--tool-table", default=str(default_tool_table_path()))
    show_tool_parser.add_argument("--tool-metadata", default=str(default_tool_metadata_path()))
    show_tool_parser.add_argument("--json", action="store_true", help="Emit JSON instead of human-readable output.")

    recommend_parser = subparsers.add_parser("recommend", help="Recommend feeds and speeds for a toolpath envelope.")
    recommend_parser.add_argument("--machine", default="mymill", help="Machine profile name or YAML path.")
    recommend_parser.add_argument("--machine-ini", help="Optional LinuxCNC INI path to import a machine envelope from.")
    recommend_parser.add_argument(
        "--machine-calibration",
        help="Optional calibration YAML used only with --machine-ini for power, torque RPM, and safety scales.",
    )
    tool_group = recommend_parser.add_mutually_exclusive_group(required=True)
    tool_group.add_argument("--tool", help="Bundled tool profile name or YAML path.")
    tool_group.add_argument("--tool-id", help="Tool ID from the YAML tool database.")
    tool_group.add_argument("--tool-number", type=int, help="Tool number from tool.tbl.")
    recommend_parser.add_argument("--tool-database", default=str(default_tool_database_path()))
    recommend_parser.add_argument("--tool-table", default=str(default_tool_table_path()))
    recommend_parser.add_argument("--tool-metadata", default=str(default_tool_metadata_path()))
    recommend_parser.add_argument("--material", required=True, help="Bundled material profile name or YAML path.")
    recommend_parser.add_argument("--strategy", default="standard", help="Strategy profile name or YAML path.")
    recommend_parser.add_argument("--doc-mm", type=float, help="Fixed axial DOC in mm.")
    recommend_parser.add_argument("--doc-min-mm", type=float, help="Minimum DOC in mm.")
    recommend_parser.add_argument("--doc-max-mm", type=float, help="Maximum DOC in mm.")
    recommend_parser.add_argument("--woc-mm", type=float, help="Fixed radial WOC in mm.")
    recommend_parser.add_argument("--woc-min-mm", type=float, help="Minimum WOC in mm.")
    recommend_parser.add_argument("--woc-max-mm", type=float, help="Maximum WOC in mm.")
    recommend_parser.add_argument("--surface-speed-min-m-min", type=float, help="Override minimum surface speed.")
    recommend_parser.add_argument("--surface-speed-max-m-min", type=float, help="Override maximum surface speed.")
    recommend_parser.add_argument("--chipload-min-mm", type=float, help="Override minimum chipload per tooth.")
    recommend_parser.add_argument("--chipload-max-mm", type=float, help="Override maximum chipload per tooth.")
    recommend_parser.add_argument("--spindle-power-kw", type=float, help="Override spindle power for the machine.")
    recommend_parser.add_argument("--peak-torque-rpm", type=float, help="Override peak torque RPM.")
    recommend_parser.add_argument("--max-feed-mm-min", type=float, help="Override machine max feed.")
    recommend_parser.add_argument("--min-rpm", type=float, help="Override machine minimum RPM.")
    recommend_parser.add_argument("--max-rpm", type=float, help="Override machine maximum RPM.")
    recommend_parser.add_argument("--max-deflection-mm", type=float, help="Override maximum allowable tool deflection.")
    recommend_parser.add_argument(
        "--pilot-diameter-mm", type=float,
        help="Pilot hole a twist drill opens; its torque and thrust are for the ring outside it.",
    )
    recommend_parser.add_argument("--adaptive", action="store_true", help="Enable adaptive / constant engagement math.")
    recommend_parser.add_argument("--workholding-mode", choices=["normal", "gentle", "very_gentle"], default="normal")
    recommend_parser.add_argument("--seed", type=int, default=0, help="Deterministic optimizer seed.")
    recommend_parser.add_argument("--restarts", type=int, default=48, help="Optimizer restarts.")
    recommend_parser.add_argument("--json", action="store_true", help="Emit JSON instead of human-readable output.")

    power_parser = subparsers.add_parser(
        "calibrate-power",
        help="Measured cutting energy for a material, from spindle power read at idle and while cutting.",
    )
    power_parser.add_argument("--machine", default="mymill", help="Machine profile the factor is for.")
    power_parser.add_argument("--material", required=True, help="Material profile name.")
    power_parser.add_argument("--diameter-mm", type=float, required=True, help="End mill diameter.")
    power_parser.add_argument("--flutes", type=int, required=True)
    power_parser.add_argument("--helix-deg", type=float, default=30.0, help="Helix angle (default 30).")
    power_parser.add_argument("--rpm", type=float, required=True, help="Spindle speed for idle and cutting readings.")
    power_parser.add_argument("--doc-mm", type=float, required=True, help="Stepdown of the straight cuts.")
    power_parser.add_argument("--woc-mm", type=float, required=True, help="Width of the straight cuts.")
    power_parser.add_argument("--idle-w", type=float, required=True, help="Power at the same RPM out of the cut, in W.")
    power_parser.add_argument(
        "--cut", action="append", required=True, metavar="FEED:WATTS",
        help="Feed in mm/min and the power read while cutting, in W. Repeat for each cut.",
    )
    power_parser.add_argument(
        "--efficiency", type=float, default=DEFAULT_DRIVE_EFFICIENCY,
        help=f"Share of the extra power that reaches the cut (default {DEFAULT_DRIVE_EFFICIENCY}, for a meter on the "
             "drive's supply; about 0.9 for a drive that reads out its output power).",
    )

    deflection_parser = subparsers.add_parser(
        "calibrate-deflection",
        help="Holder and spindle compliance, from a known side force and the deflection it gives.",
    )
    deflection_parser.add_argument("--machine", default="mymill", help="Machine profile the value is for.")
    deflection_parser.add_argument("--diameter-mm", type=float, required=True)
    deflection_parser.add_argument("--tool-material", choices=["carbide", "hss"], default="carbide")
    deflection_parser.add_argument("--stickout-mm", type=float, required=True, help="Tool length out of the holder.")
    deflection_parser.add_argument("--flute-length-mm", type=float, required=True)
    deflection_parser.add_argument("--shank-diameter-mm", type=float, help="Defaults to the cutting diameter.")
    deflection_parser.add_argument("--shoulder-length-mm", type=float)
    deflection_parser.add_argument(
        "--load-from-tip-mm", type=float, default=0.0,
        help="Where the force pulls, measured up from the tip; put the indicator at the tip.",
    )
    deflection_parser.add_argument(
        "--reading", action="append", required=True, metavar="FORCE_N:TIP_MM[:NUT_MM]",
        help="Side force in N (kg x 9.81), indicator reading at the tip in mm, and optionally at the collet nut. "
             "Repeat for each force.",
    )

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)

    if args.command == "list-profiles":
        return _run_list_profiles(args.kind)
    if args.command == "list-tools":
        return _run_list_tools(args)
    if args.command == "show-tool":
        return _run_show_tool(args)
    if args.command == "recommend":
        return _run_recommend(args)
    if args.command == "calibrate-power":
        return _run_calibrate_power(args)
    if args.command == "calibrate-deflection":
        return _run_calibrate_deflection(args)
    parser.error(f"unsupported command: {args.command}")
    return 2


def _run_list_profiles(kind: str) -> int:
    kinds = ["machines", "tools", "materials", "strategies", "tool_families"] if kind == "all" else [kind]
    for profile_kind in kinds:
        print(f"{profile_kind}:")
        for name in list_builtin_profiles(profile_kind):
            print(f"  {name}")
    return 0


def _run_list_tools(args: argparse.Namespace) -> int:
    catalog = list_tool_catalog(args.tool_database)
    if args.json:
        print(json.dumps([entry.as_dict() for entry in catalog], indent=2, sort_keys=True))
        return 0

    for entry in catalog:
        number = "-" if entry.tool_number is None else f"T{entry.tool_number}"
        diameter = "-" if entry.diameter_mm is None else f"{entry.diameter_mm:.3f} mm"
        print(f"{entry.tool_id:<32} {number:<6} {diameter:<10} {entry.label}")
    return 0


def _run_show_tool(args: argparse.Namespace) -> int:
    try:
        tool = _load_tool_from_selector(args)
    except (ValueError, FileNotFoundError) as exc:
        print(str(exc), file=sys.stderr)
        return 1

    if args.json:
        print(json.dumps(asdict(tool), indent=2, sort_keys=True))
    else:
        print(_render_tool_text(tool))
    return 0


def _run_recommend(args: argparse.Namespace) -> int:
    try:
        machine = _load_machine(args)
        tool = _load_tool(args)
        material = load_material_profile(args.material)
        strategy = load_strategy_profile(args.strategy)
    except (ValueError, FileNotFoundError) as exc:
        print(str(exc), file=sys.stderr)
        return 1

    if args.spindle_power_kw is not None:
        machine = replace(machine, spindle_power_kw=args.spindle_power_kw)
    if args.peak_torque_rpm is not None:
        machine = replace(machine, peak_torque_rpm=args.peak_torque_rpm)
    if args.max_feed_mm_min is not None:
        machine = replace(machine, max_feed_mm_min=args.max_feed_mm_min)
    if args.min_rpm is not None:
        machine = replace(machine, min_rpm=args.min_rpm)
    if args.max_rpm is not None:
        machine = replace(machine, max_rpm=args.max_rpm)

    from .calculator import drill_pilot_advice, resolve_defaults, resolve_surface_speed
    explicit_surface = (
        Range(args.surface_speed_min_m_min, args.surface_speed_max_m_min)
        if args.surface_speed_min_m_min is not None and args.surface_speed_max_m_min is not None else None
    )
    explicit_chip = (
        Range(args.chipload_min_mm, args.chipload_max_mm)
        if args.chipload_min_mm is not None and args.chipload_max_mm is not None else None
    )
    defaults = resolve_defaults(machine, tool, material, strategy,
                                surface_speed=explicit_surface, chipload=explicit_chip)
    try:
        default_surface_speed, speed_warnings = resolve_surface_speed(
            machine, tool, material, strategy, defaults, surface_speed=explicit_surface)
    except ValueError as exc:
        print(str(exc), file=sys.stderr)
        return 1
    speed_warnings.extend(builtin_override_notes(material=material, strategy=strategy, tool_family=tool.family))
    if explicit_chip is None and defaults["chipload"].note:
        speed_warnings.append(defaults["chipload"].note)
    for warning in speed_warnings:
        print(f"warning: {warning}", file=sys.stderr)
    default_chipload = defaults["chipload"].final_range
    constraints = CutConstraints(
        doc_mm=_range_from_args(args.doc_mm, args.doc_min_mm, args.doc_max_mm, "DOC"),
        woc_mm=_range_from_args(args.woc_mm, args.woc_min_mm, args.woc_max_mm, "WOC"),
        surface_speed_m_min=_range_from_args(
            None,
            args.surface_speed_min_m_min,
            args.surface_speed_max_m_min,
            "surface speed",
            fallback=default_surface_speed,
        ),
        chipload_mm=_range_from_args(
            None,
            args.chipload_min_mm,
            args.chipload_max_mm,
            "chipload",
            fallback=default_chipload,
        ),
        adaptive=args.adaptive or strategy.adaptive,
        radial_chip_thinning=True if args.adaptive else strategy.resolved_radial_chip_thinning,
        plunge_rate_scale=strategy.plunge_rate_scale,
        max_deflection_mm=args.max_deflection_mm or tool.max_deflection_mm * strategy.resolved_deflection_scale,
        deflection_policy=strategy.resolved_deflection_policy,
        pilot_diameter_mm=args.pilot_diameter_mm,
    )

    request = RecommendationRequest(
        machine=machine,
        tool=tool,
        material=material,
        constraints=constraints,
        strategy=strategy,
        restarts=args.restarts,
        seed=args.seed,
        workholding_mode=args.workholding_mode,
    )

    try:
        result = recommend_cut(request)
    except NoValidCutError as exc:
        if isinstance(exc, NoValidCutError) and exc.best_attempt is not None:
            error = str(exc) + drill_pilot_advice(request, exc.best_attempt)
            if args.json:
                print(json.dumps({"error": error, "best_attempt": exc.best_attempt.as_dict()}, indent=2, sort_keys=True))
            else:
                print(error, file=sys.stderr)
                print(_render_text(machine.name, tool.name, material.name, strategy.name, exc.best_attempt), file=sys.stderr)
        else:
            print(str(exc), file=sys.stderr)
        return 1

    payload = {
        "machine": machine.name,
        "tool": tool.name,
        "tool_id": tool.tool_id,
        "tool_number": tool.tool_number,
        "material": material.name,
        "strategy": strategy.name,
        "adaptive": constraints.adaptive,
        "recommendation": result.as_dict(),
    }
    if args.json:
        print(json.dumps(payload, indent=2, sort_keys=True))
    else:
        print(_render_text(machine.name, tool.name, material.name, strategy.name, result))
    return 0


def _load_machine(args: argparse.Namespace):
    if args.machine_ini:
        calibration_path = args.machine_calibration or default_machine_calibration_path()
        return load_machine_profile_from_ini(args.machine_ini, calibration_path)
    return load_machine_profile(args.machine)


def _load_tool(args: argparse.Namespace) -> ToolProfile:
    if getattr(args, "tool_id", None):
        return resolve_tool_by_id(args.tool_id, args.tool_database)
    if args.tool_number is not None:
        return resolve_tool_by_number(
            args.tool_number,
            args.tool_table,
            args.tool_metadata,
            tool_database_path=args.tool_database,
        )
    return load_tool_profile(args.tool)


def _load_tool_from_selector(args: argparse.Namespace) -> ToolProfile:
    return _load_tool(args)


def _range_from_args(
    fixed: float | None,
    minimum: float | None,
    maximum: float | None,
    label: str,
    *,
    fallback: Range | None = None,
) -> Range:
    if fixed is not None:
        return Range.fixed(fixed)
    if minimum is not None and maximum is not None:
        return Range(minimum, maximum)
    if fallback is not None and minimum is None and maximum is None:
        return fallback
    raise SystemExit(f"{label} requires either a fixed value or both min and max values.")


def _render_tool_text(tool: ToolProfile) -> str:
    lines = [
        f"Tool ID:             {tool.tool_id or '-'}",
        f"Tool:                T{tool.tool_number} {tool.name}" if tool.tool_number is not None else f"Tool:                {tool.name}",
        f"Family:              {tool.family}",
        f"Status:              {tool.status}",
        f"Manufacturer:        {tool.manufacturer or '-'}",
        f"Product:             {tool.product_name or '-'}",
        f"Coating:             {tool.coating or '-'}",
        f"Source Label:        {tool.source_label or '-'}",
        f"Diameter:            {tool.diameter_mm:.3f} mm",
        f"Flutes:              {tool.flutes}",
        f"Tool Material:       {tool.tool_material}",
        f"Stickout:            {tool.stickout_mm:.3f} mm",
        f"Flute Length:        {'-' if tool.flute_length_mm is None else f'{tool.flute_length_mm:.3f} mm'}",
        f"Helix Angle:         {tool.helix_angle_deg:.1f} deg",
        f"Ballnose:            {'yes' if tool.ballnose else 'no'}",
        f"Max Deflection:      {tool.max_deflection_mm:.4f} mm",
    ]
    if tool.product_url:
        lines.append(f"Product URL:         {tool.product_url}")
    if tool.material_adjustments:
        lines.extend(["", "Material Adjustments"])
        for material_name, adjustment in sorted(tool.material_adjustments.items()):
            parts = [material_name]
            if adjustment.surface_speed_scale != 1.0:
                parts.append(f"surface x{adjustment.surface_speed_scale:.2f}")
            if adjustment.chipload_scale != 1.0:
                parts.append(f"chipload x{adjustment.chipload_scale:.2f}")
            if len(parts) == 1:
                parts.append("no change")
            lines.append(f"  {'; '.join(parts)}")
    if tool.material_overrides:
        lines.extend(["", "Material Overrides"])
        for material_name, override in sorted(tool.material_overrides.items()):
            parts = [material_name]
            if override.surface_speed_m_min is not None:
                parts.append(
                    f"surface {override.surface_speed_m_min.minimum:.1f}-{override.surface_speed_m_min.maximum:.1f} m/min"
                )
            if override.chipload_mm is not None:
                parts.append(f"chipload {override.chipload_mm.minimum:.4f}-{override.chipload_mm.maximum:.4f} mm")
            lines.append(f"  {'; '.join(parts)}")
    if tool.notes:
        lines.extend(["", f"Notes: {tool.notes}"])
    return "\n".join(lines)


def _render_text(machine_name: str, tool_name: str, material_name: str, strategy_name: str, result) -> str:
    lines = [
        f"Machine: {machine_name}",
        f"Tool:    {tool_name}",
        f"Material:{material_name}",
        f"Strategy:{strategy_name}",
        "",
        "Recommendation",
        f"  RPM:                {result.rpm:.0f}",
        f"  Feed:               {result.feed_mm_min:.1f} mm/min",
        f"  Plunge:             {result.plunge_mm_min:.1f} mm/min",
        f"  DOC:                {result.doc_mm:.3f} mm",
        f"  WOC:                {result.woc_mm:.3f} mm",
        f"  Surface Speed:      {result.surface_speed_m_min:.1f} m/min",
        f"  Chipload:           {result.chipload_mm:.4f} mm/tooth",
        f"  Adjusted Chipload:  {result.adjusted_chipload_mm:.4f} mm/tooth",
        "",
        "Loads",
        f"  MRR:                {result.mrr_cm3_min:.2f} cm^3/min",
        f"  Power:              {result.power_kw:.3f} kW",
        f"  Torque:             {result.torque_nm:.3f} Nm",
        f"  Avail. Torque:      {result.available_torque_nm:.3f} Nm",
        f"  Cutting Force:      {result.cutting_force_n:.1f} N",
        f"  Deflection:         {result.deflection_mm:.4f} mm",
        "",
        "Geometry",
        f"  Effective Diameter: {result.effective_diameter_mm:.3f} mm",
        f"  Engagement Angle:   {result.tool_engagement_angle_deg:.1f} deg",
        f"  Axial Thin Factor:  {result.axial_chip_thinning_factor:.4f}",
        f"  Radial Thin Factor: {result.radial_chip_thinning_factor:.4f}",
        f"  Feed Factor:        {result.feed_correction_factor:.4f}",
        "",
        "Limiting Constraints",
    ]
    for name in result.limiting_constraints:
        utilization = result.constraint_utilization.get(name, 0.0) * 100.0
        lines.append(f"  {name}: {utilization:.1f}%")
    if result.violations:
        lines.extend(["", "Violations"])
        lines.extend(f"  {name}: {value:.4f}" for name, value in sorted(result.violations.items()))
    return "\n".join(lines)


def _numbers(text: str, label: str, count: tuple[int, ...]) -> list[float]:
    try:
        values = [float(part) for part in text.split(":")]
    except ValueError:
        values = []
    if len(values) not in count:
        raise ValueError(f"{label} {text!r}: expected {' or '.join(str(n) for n in count)} numbers separated by ':'")
    return values


def _machine_file(name: str) -> str:
    path = config_root() / "mymill_feeds" / "profiles" / "machines" / f"{name}.yaml"
    where = str(path) if path.is_file() else f"the '{name}' machine profile"
    if default_machine_calibration_path().is_file():
        where += f" (and {default_machine_calibration_path()} if you use --machine-ini)"
    return where


def _run_calibrate_power(args: argparse.Namespace) -> int:
    try:
        tool = ToolProfile(
            name="calibration end mill", tool_material="carbide", diameter_mm=args.diameter_mm, flutes=args.flutes,
            stickout_mm=args.doc_mm + 3.0 * args.diameter_mm, flute_length_mm=max(args.doc_mm, 2.0 * args.diameter_mm),
            helix_angle_deg=args.helix_deg,
        )
        result = calibrate_power(
            load_machine_profile(args.machine), load_material_profile(args.material), tool,
            rpm=args.rpm, doc_mm=args.doc_mm, woc_mm=args.woc_mm, idle_w=args.idle_w,
            cuts=[tuple(_numbers(cut, "Cut", (2,))) for cut in args.cut], efficiency=args.efficiency,
        )
    except ValueError as exc:
        print(str(exc), file=sys.stderr)
        return 1
    print(power_report(result, machine_file=_machine_file(args.machine)))
    return 0


def _run_calibrate_deflection(args: argparse.Namespace) -> int:
    try:
        tool = ToolProfile(
            name="calibration tool", tool_material=args.tool_material, diameter_mm=args.diameter_mm, flutes=2,
            stickout_mm=args.stickout_mm, flute_length_mm=args.flute_length_mm,
            shank_diameter_mm=args.shank_diameter_mm, shoulder_length_mm=args.shoulder_length_mm,
        )
        readings = []
        for text in args.reading:
            values = _numbers(text, "Reading", (2, 3))
            readings.append((values[0], values[1], values[2] if len(values) == 3 else None))
        result = calibrate_deflection(tool, readings, load_from_tip_mm=args.load_from_tip_mm)
    except ValueError as exc:
        print(str(exc), file=sys.stderr)
        return 1
    print(deflection_report(result, machine_file=_machine_file(args.machine)))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
