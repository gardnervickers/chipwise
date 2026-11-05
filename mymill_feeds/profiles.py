from __future__ import annotations

import math
import os
import re
from dataclasses import fields, replace
from pathlib import Path
from typing import Any

import yaml

from .package_files import package_folder
from .models import (
    GeometrySource,
    MachineProfile,
    MaterialProfile,
    Range,
    SpindleRange,
    StrategyProfile,
    ToolCatalogEntry,
    ToolFamilyProfile,
    ToolMaterialAdjustment,
    ToolMaterialOverride,
    ToolProfile,
    ToolTableEntry,
    ToolingRecommendation,
)

TOOL_TABLE_PATTERN = re.compile(r"^T(?P<tool>\d+)\s+P(?P<pocket>\d+)\s*(?P<body>.*?)\s*;\s*(?P<label>.*)$")
TOOL_TABLE_VALUE_PATTERN = re.compile(r"(?P<key>[A-Z])\+(?P<value>[-+]?\d+(?:\.\d+)?)")

DEFAULT_MACHINE_SCALES = {
    "power_scale": 0.9,
    "torque_scale": 0.9,
    "surface_speed_scale": 0.9,
    "chipload_scale": 0.9,
}


def repo_root() -> Path:
    return Path(__file__).resolve().parent.parent


def config_root() -> Path:
    """Optional external machine/catalog workspace; never inferred from a sibling checkout."""
    value = os.environ.get("FUSION_CAM_CONFIG_ROOT")
    return Path(value).expanduser().resolve() if value else repo_root()


def default_machine_ini_path() -> Path:
    return config_root() / "mymill.ini"


def default_machine_calibration_path() -> Path:
    return config_root() / "mymill_feeds" / "data" / "mymill_calibration.yaml"


def default_tool_table_path() -> Path:
    return config_root() / "tool.tbl"


def default_tool_database_path() -> Path:
    return config_root() / "mymill_feeds" / "data" / "tools.yaml"


def default_tool_metadata_path() -> Path:
    return config_root() / "mymill_feeds" / "data" / "tool_table_tools.yaml"


def list_builtin_profiles(kind: str) -> list[str]:
    base = package_folder() / "profiles" / kind
    names = {path.stem for path in base.iterdir() if path.suffix == ".yaml"}
    external = config_root() / "mymill_feeds" / "profiles" / kind
    names.update(path.stem for path in external.glob("*.yaml"))
    return sorted(names)


def load_machine_profile(name_or_path: str) -> MachineProfile:
    return _load_profile("machines", name_or_path)


def load_tool_profile(name_or_path: str) -> ToolProfile:
    return _load_profile("tools", name_or_path)


def load_material_profile(name_or_path: str) -> MaterialProfile:
    return _load_profile("materials", name_or_path)


def load_strategy_profile(name_or_path: str) -> StrategyProfile:
    return _load_profile("strategies", name_or_path)


def load_tool_family_profile(name_or_path: str) -> ToolFamilyProfile:
    return _load_profile("tool_families", name_or_path)


def load_machine_profile_from_ini(path: str | Path, calibration_path: str | Path | None = None) -> MachineProfile:
    import configparser  # only the CLI's --machine-ini path needs it, so palette runs skip the import

    parser = configparser.ConfigParser(strict=False)
    parser.read(path)

    machine_name = parser.get("EMC", "machine", fallback=Path(path).stem)
    default_rpm = parser.getfloat("DISPLAY", "default_spindle_speed", fallback=300.0)
    max_rpm = parser.getfloat("SPINDLE_0", "output_max_limit", fallback=default_rpm)
    display_feed = parser.getfloat("DISPLAY", "max_linear_velocity", fallback=100.0) * 60.0
    traj_feed = parser.getfloat("TRAJ", "max_linear_velocity", fallback=display_feed / 60.0) * 60.0
    calibration_file = Path(calibration_path or default_machine_calibration_path())
    calibration = load_machine_calibration(calibration_file, max_rpm, default_rpm)
    measured = _measured_calibration(_load_yaml(calibration_file) if calibration_file.exists() else {},
                                     f"calibration file {str(calibration_file)!r}")

    return MachineProfile(
        name=machine_name,
        min_rpm=float(calibration["min_rpm"]),
        max_rpm=max_rpm,
        peak_torque_rpm=float(calibration["peak_torque_rpm"]),
        max_feed_mm_min=min(display_feed, traj_feed),
        spindle_power_kw=float(calibration["spindle_power_kw"]),
        description=(
            "Merged from LinuxCNC INI and machine calibration. INI remains authoritative for feed and "
            "maximum spindle envelope; calibration is authoritative for power, peak torque RPM, "
            "minimum RPM, and safety scales."
        ),
        power_scale=float(calibration["power_scale"]),
        torque_scale=float(calibration["torque_scale"]),
        surface_speed_scale=float(calibration["surface_speed_scale"]),
        chipload_scale=float(calibration["chipload_scale"]),
        **measured,
    )


def load_machine_calibration(
    path: str | Path,
    max_rpm: float,
    default_rpm: float,
) -> dict[str, float]:
    calibration_path = Path(path)
    data = _load_yaml(calibration_path) if calibration_path.exists() else {}
    merged = {
        "spindle_power_kw": 1.5,
        "peak_torque_rpm": max_rpm,
        "min_rpm": max(1.0, default_rpm),
        **DEFAULT_MACHINE_SCALES,
        **data,
    }
    # energy_factors is a table, read by _measured_calibration.
    return {key: float(value) for key, value in merged.items() if key != "energy_factors"}


def default_constraints(machine: MachineProfile, tool: ToolProfile, material: MaterialProfile) -> tuple[Range, Range]:
    """Profile surface-speed and chipload ranges before any strategy scaling."""
    from .calculator import resolve_defaults
    defaults = resolve_defaults(machine, tool, material, StrategyProfile(name="neutral"))
    return defaults["surface_speed"].final_range, defaults["chipload"].final_range


def parse_tool_table(path: str | Path) -> list[ToolTableEntry]:
    entries: list[ToolTableEntry] = []
    with Path(path).open("r", encoding="utf-8") as handle:
        for raw_line in handle:
            line = raw_line.strip()
            if not line:
                continue
            match = TOOL_TABLE_PATTERN.match(line)
            if not match:
                continue
            values = {item.group("key"): item.group("value") for item in TOOL_TABLE_VALUE_PATTERN.finditer(match.group("body"))}
            entries.append(
                ToolTableEntry(
                    tool_number=int(match.group("tool")),
                    pocket=int(match.group("pocket")),
                    diameter_mm=_maybe_float(values.get("D")),
                    z_offset_mm=_maybe_float(values.get("Z")),
                    label=match.group("label").strip(),
                )
            )
    return entries


def list_tool_catalog(
    tool_database_path: str | Path | None = None,
) -> list[ToolCatalogEntry]:
    database = load_tool_database(tool_database_path or default_tool_database_path())
    catalog: list[ToolCatalogEntry] = []
    for tool_id, tool in sorted(database.items()):
        catalog.append(
            ToolCatalogEntry(
                tool_id=tool_id,
                tool_number=tool.tool_number,
                diameter_mm=tool.diameter_mm,
                label=tool.name,
                has_metadata=True,
                missing_fields=(),
                tool=tool,
            )
        )
    return catalog


def resolve_tool_by_id(
    tool_id: str,
    tool_database_path: str | Path | None = None,
) -> ToolProfile:
    database = load_tool_database(tool_database_path or default_tool_database_path())
    if tool_id not in database:
        available = ", ".join(sorted(database))
        raise FileNotFoundError(f"unknown tool id '{tool_id}'. Available: {available}")
    return database[tool_id]


def load_tool_database(path: str | Path) -> dict[str, ToolProfile]:
    database_path = Path(path)
    data = _load_yaml(database_path)
    tools = data.get("tools", {})
    return {str(tool_id): _build_tool_profile(tool_data, default_name=str(tool_id), tool_id=str(tool_id)) for tool_id, tool_data in tools.items()}


def list_tool_table_catalog(
    tool_table_path: str | Path | None = None,
    tool_metadata_path: str | Path | None = None,
) -> list[ToolCatalogEntry]:
    table_path = Path(tool_table_path or default_tool_table_path())
    metadata_path = Path(tool_metadata_path or default_tool_metadata_path())
    entries = parse_tool_table(table_path)
    metadata = load_tool_metadata(metadata_path)
    catalog: list[ToolCatalogEntry] = []

    for entry in entries:
        raw = metadata.get(entry.tool_number)
        missing = _missing_tool_fields(entry, raw)
        tool = None
        if not missing:
            tool = _build_tool_from_table_entry(entry, raw)
        catalog.append(
            ToolCatalogEntry(
                tool_id=f"t{entry.tool_number}",
                tool_number=entry.tool_number,
                diameter_mm=entry.diameter_mm,
                label=entry.label,
                has_metadata=not missing,
                missing_fields=tuple(missing),
                tool=tool,
            )
        )

    return catalog


def resolve_tool_by_number(
    tool_number: int,
    tool_table_path: str | Path | None = None,
    tool_metadata_path: str | Path | None = None,
    *,
    tool_database_path: str | Path | None = None,
) -> ToolProfile:
    database_match = _resolve_tool_by_number_from_database(tool_number, tool_database_path)
    if database_match is not None:
        return database_match

    table_path = Path(tool_table_path or default_tool_table_path())
    metadata_path = Path(tool_metadata_path or default_tool_metadata_path())
    metadata = load_tool_metadata(metadata_path)
    entries = {entry.tool_number: entry for entry in parse_tool_table(table_path)}

    if tool_number not in entries:
        raise FileNotFoundError(f"tool T{tool_number} was not found in {table_path}")

    entry = entries[tool_number]
    raw = metadata.get(tool_number)
    missing = _missing_tool_fields(entry, raw)
    if missing:
        raise ValueError(
            f"tool T{tool_number} is missing calculator metadata: {', '.join(missing)}. "
            f"Add it to {metadata_path}."
        )

    return _build_tool_from_table_entry(entry, raw)


def _resolve_tool_by_number_from_database(
    tool_number: int,
    tool_database_path: str | Path | None = None,
) -> ToolProfile | None:
    database = load_tool_database(tool_database_path or default_tool_database_path())
    for tool in database.values():
        if tool.tool_number == tool_number:
            return tool
    return None


def load_tool_metadata(path: str | Path) -> dict[int, dict[str, Any]]:
    metadata_path = Path(path)
    data = _load_yaml(metadata_path)
    tools = data.get("tools", {})
    return {int(tool_number): values for tool_number, values in tools.items()}


# Parsed profiles keyed by (kind, resolved file). Profiles are frozen
# dataclasses, so one parsed object can be shared. Each entry remembers the
# file's modification time, size and inode, so an edited or replaced file is
# parsed again on its next load; lookup still resolves the file on every call,
# so a new external profile shadows a built-in one at once.
_PROFILE_CACHE: dict[tuple[str, str], tuple[tuple[int, int, int], Any]] = {}


def clear_profile_cache() -> None:
    """Forget parsed profiles, so the next load of each one re-reads its file."""
    _PROFILE_CACHE.clear()


def _file_signature(path: Any) -> tuple[int, int, int] | None:
    try:
        stat = os.stat(path)
    except (OSError, TypeError, ValueError):
        return None
    return (stat.st_mtime_ns, stat.st_size, stat.st_ino)


def _profile_source(kind: str, name_or_path: str) -> Any:
    path = Path(name_or_path)
    external = config_root() / "mymill_feeds" / "profiles" / kind / f"{name_or_path}.yaml"
    if not path.exists() and external.is_file():
        path = external
    if path.exists():
        return path
    base = package_folder() / "profiles" / kind / f"{name_or_path}.yaml"
    if not base.is_file():
        available = ", ".join(list_builtin_profiles(kind))
        raise FileNotFoundError(f"unknown {kind[:-1]} profile '{name_or_path}'. Available: {available}")
    return base


def _load_profile(kind: str, name_or_path: str) -> Any:
    return _load_cached(kind, _profile_source(kind, name_or_path))


def _load_cached(kind: str, source: Any) -> Any:
    key = (kind, str(source))
    signature = _file_signature(source)
    cached = _PROFILE_CACHE.get(key)
    if cached is not None and signature is not None and cached[0] == signature:
        return cached[1]
    profile = _build_profile(kind, _load_yaml(source))
    if signature is not None:
        _PROFILE_CACHE[key] = (signature, profile)
    return profile


_OVERRIDE_LABELS = {"materials": "material", "strategies": "strategy", "tool_families": "tool family"}
_FIELD_LABELS = {
    "unit_power_kw_per_cm3_min": "unit power",
    "chip_thickness_exponent": "chip-thickness exponent",
    "tooling": "cutting speeds and chiploads",
    "material_adjustments": "material adjustments",
}


def builtin_override_notes(
    *,
    material: MaterialProfile | None = None,
    strategy: StrategyProfile | None = None,
    tool_family: str | None = None,
) -> list[str]:
    """Warnings for profiles in use that differ from chipwise's built-in of the same name.

    A profile in the config checkout replaces the built-in one with its name
    (that is where the profile editors save), so a stale copy there silently
    hides corrected package values. Each note names what differs and the file
    to delete. Tool families are also checked for material adjustments that
    name no known material, which the calculator would never apply.
    """
    notes: list[str] = []
    if material is not None:
        notes.extend(_override_note("materials", material))
    if strategy is not None:
        notes.extend(_override_note("strategies", strategy))
    if tool_family is not None:
        family = load_tool_family_profile(tool_family)
        notes.extend(_override_note("tool_families", family))
        unknown = sorted(set(family.material_adjustments) - set(list_builtin_profiles("materials")))
        if unknown:
            notes.append(
                f"Tool family '{family.name}' has material adjustments for {', '.join(unknown)}, "
                "which name no material profile, so they are never applied. "
                "Rename them to a material profile name, such as a36_hot_rolled."
            )
    return notes


def _override_note(kind: str, profile: Any) -> list[str]:
    builtin_source = package_folder() / "profiles" / kind / f"{profile.name}.yaml"
    if not builtin_source.is_file():
        return []
    differences = _profile_differences(kind, profile, _load_cached(kind, builtin_source))
    if not differences:
        return []
    label = _OVERRIDE_LABELS[kind]
    external = config_root() / "mymill_feeds" / "profiles" / kind / f"{profile.name}.yaml"
    if external.is_file() and _load_cached(kind, external) == profile:
        where, remedy = str(external), "Delete that file to use the built-in values"
    else:
        where, remedy = "a profile file outside chipwise", "Use the built-in profile"
    return [
        f"Using {label} '{profile.name}' from {where} instead of chipwise's built-in; "
        f"they differ in {'; '.join(differences)}. {remedy}, or keep the copy if the change is intended."
    ]


def _profile_differences(kind: str, ours: Any, builtin: Any) -> list[str]:
    if kind == "strategies":
        # Missing policies are inferred, so compare what applies.
        ours, builtin = (replace(profile, deflection_policy=profile.resolved_deflection_policy,
                                 deflection_scale=profile.resolved_deflection_scale,
                                 radial_chip_thinning=profile.resolved_radial_chip_thinning)
                         for profile in (ours, builtin))
    differences = []
    for item in fields(ours):
        if item.name in {"name", "description"}:
            continue
        value, reference = getattr(ours, item.name), getattr(builtin, item.name)
        if value == reference:
            continue
        label = _FIELD_LABELS.get(item.name, item.name.replace("_", " "))
        if isinstance(value, float) and isinstance(reference, float):
            differences.append(f"{label} {value:g} (built-in {reference:g})")
        elif isinstance(value, (str, bool)) and isinstance(reference, (str, bool)):
            differences.append(f"{label} {value} (built-in {reference})")
        else:
            differences.append(label)
    return differences


def _build_profile(kind: str, data: dict[str, Any]) -> Any:
    if kind == "machines":
        return _build_machine_profile(data)
    if kind == "tools":
        return _build_tool_profile(data)
    if kind == "materials":
        return _build_material_profile(data)
    if kind == "strategies":
        return _build_strategy_profile(data)
    if kind == "tool_families":
        return _build_tool_family_profile(data)
    raise ValueError(f"unsupported profile kind: {kind}")


def _load_yaml(path: Any) -> dict[str, Any]:
    if hasattr(path, "open"):
        handle = path.open("r", encoding="utf-8")
    else:
        handle = Path(path).open("r", encoding="utf-8")
    with handle:
        return yaml.safe_load(handle) or {}


def _build_machine_profile(data: dict[str, Any]) -> MachineProfile:
    ranges = tuple(
        SpindleRange(
            name=str(item["name"]),
            min_rpm=float(item["min_rpm"]),
            max_rpm=float(item["max_rpm"]),
            peak_torque_rpm=float(item["peak_torque_rpm"]),
            spindle_power_kw=(None if item.get("spindle_power_kw") is None else float(item["spindle_power_kw"])),
        )
        for item in data.get("speed_ranges", []) or []
    )
    for spindle_range in ranges:
        if not 0 < spindle_range.min_rpm <= spindle_range.max_rpm or spindle_range.peak_torque_rpm <= 0:
            raise ValueError(f"invalid spindle range {spindle_range.name!r}")
    def derived(name, pick):
        if name in data:
            return float(data[name])
        if not ranges:
            raise KeyError(name)
        return float(pick(ranges))
    return MachineProfile(
        name=data["name"],
        description=data.get("description", ""),
        min_rpm=derived("min_rpm", lambda rs: min(r.min_rpm for r in rs)),
        max_rpm=derived("max_rpm", lambda rs: max(r.max_rpm for r in rs)),
        peak_torque_rpm=derived("peak_torque_rpm", lambda rs: min(r.peak_torque_rpm for r in rs)),
        max_feed_mm_min=float(data["max_feed_mm_min"]),
        spindle_power_kw=float(data["spindle_power_kw"]),
        power_scale=float(data.get("power_scale", 1.0)),
        torque_scale=float(data.get("torque_scale", 1.0)),
        surface_speed_scale=float(data.get("surface_speed_scale", 1.0)),
        chipload_scale=float(data.get("chipload_scale", 1.0)),
        max_thrust_n=(None if data.get("max_thrust_n") is None else float(data["max_thrust_n"])),
        speed_ranges=ranges,
        max_accel_mm_s2=(None if data.get("max_accel_mm_s2") is None else float(data["max_accel_mm_s2"])),
        **_measured_calibration(data, f"machine profile {data['name']!r}"),
    )


def _measured_calibration(data: dict[str, Any], where: str) -> dict[str, Any]:
    """energy_factors and holder_compliance_um_per_n, checked, for MachineProfile."""
    factors = data.get("energy_factors") or {}
    if not isinstance(factors, dict):
        raise ValueError(f"{where}: energy_factors must map material profile names to factors")
    parsed = []
    for material, value in factors.items():
        factor = float(value)
        if not math.isfinite(factor) or factor <= 0:
            raise ValueError(f"{where}: energy factor for {material} must be a positive number")
        parsed.append((str(material), factor))
    unknown = sorted({name for name, _ in parsed} - set(list_builtin_profiles("materials")))
    if unknown:
        raise ValueError(
            f"{where}: energy_factors names {', '.join(unknown)}, which is not a material profile, so it would "
            f"never apply. Use one of: {', '.join(list_builtin_profiles('materials'))}."
        )
    compliance = float(data.get("holder_compliance_um_per_n", 0.0) or 0.0)
    if not math.isfinite(compliance) or compliance < 0:
        raise ValueError(f"{where}: holder_compliance_um_per_n must be zero or more")
    return {"energy_factors": tuple(sorted(parsed)), "holder_compliance_um_per_n": compliance}


def _build_tool_profile(
    data: dict[str, Any],
    *,
    default_name: str | None = None,
    tool_id: str | None = None,
) -> ToolProfile:
    family_name = str(data.get("family", "flat_endmill"))
    family = load_tool_family_profile(family_name)
    return ToolProfile(
        name=data.get("name", default_name or "unnamed-tool"),
        description=data.get("description", ""),
        tool_material=str(data["tool_material"]).lower(),
        diameter_mm=float(data["diameter_mm"]),
        flutes=int(data["flutes"]),
        stickout_mm=float(data["stickout_mm"]),
        flute_length_mm=(None if data.get("flute_length_mm") is None else float(data["flute_length_mm"])),
        helix_angle_deg=float(data.get("helix_angle_deg", 30.0)),
        modulus_gpa=(None if data.get("modulus_gpa") is None else float(data["modulus_gpa"])),
        ballnose=bool(data.get("ballnose", family.ballnose)),
        max_deflection_mm=float(data.get("max_deflection_mm", 0.0254)),
        tool_id=tool_id,
        tool_number=(None if data.get("tool_number") is None else int(data["tool_number"])),
        family=family_name,
        status=str(data.get("status", "draft")),
        manufacturer=data.get("manufacturer", ""),
        product_name=data.get("product_name", ""),
        product_url=data.get("product_url", ""),
        coating=data.get("coating", ""),
        source_label=data.get("source_label", ""),
        notes=data.get("notes", ""),
        tags=tuple(data.get("tags", [])),
        **_tool_geometry_fields(data),
        material_adjustments=_parse_material_adjustments(data.get("material_adjustments", {})),
        material_overrides=_parse_material_overrides(data.get("material_overrides", {})),
    )


def _build_material_profile(data: dict[str, Any]) -> MaterialProfile:
    tooling: dict[str, ToolingRecommendation] = {}
    for tool_material, values in data["tooling"].items():
        tooling[tool_material.lower()] = ToolingRecommendation(
            surface_speed_m_min=Range(
                minimum=float(values["surface_speed_m_min"]["min"]),
                maximum=float(values["surface_speed_m_min"]["max"]),
            ),
            chipload_ratio=Range(
                minimum=float(values["chipload_ratio"]["min"]),
                maximum=float(values["chipload_ratio"]["max"]),
            ),
        )

    return MaterialProfile(
        name=data["name"],
        description=data.get("description", ""),
        unit_power_kw_per_cm3_min=float(data["unit_power_kw_per_cm3_min"]),
        tooling=tooling,
        chip_thickness_exponent=float(data.get("chip_thickness_exponent", 0.25)),
    )


def _build_strategy_profile(data: dict[str, Any]) -> StrategyProfile:
    thinning = data.get("radial_chip_thinning")
    if thinning is not None and not isinstance(thinning, bool):
        raise ValueError(f"strategy {data.get('name')!r}: radial_chip_thinning must be true, false or left out")
    return StrategyProfile(
        name=data["name"],
        adaptive=bool(data.get("adaptive", False)),
        surface_speed_scale=float(data.get("surface_speed_scale", 1.0)),
        chipload_scale=float(data.get("chipload_scale", 1.0)),
        plunge_rate_scale=float(data.get("plunge_rate_scale", 1.0)),
        description=data.get("description", ""),
        deflection_scale=None if data.get("deflection_scale") is None else float(data["deflection_scale"]),
        deflection_policy=data.get("deflection_policy"),
        radial_chip_thinning=thinning,
    )


def _build_tool_family_profile(data: dict[str, Any]) -> ToolFamilyProfile:
    return ToolFamilyProfile(
        name=data["name"],
        geometry=str(data.get("geometry", "flat")),
        ballnose=bool(data.get("ballnose", False)),
        description=data.get("description", ""),
        material_adjustments=_parse_material_adjustments(data.get("material_adjustments", {})),
    )


def _build_tool_from_table_entry(entry: ToolTableEntry, raw: dict[str, Any]) -> ToolProfile:
    tool = _build_tool_profile(
        {
            "name": raw.get("name", entry.label or f"T{entry.tool_number}"),
            "description": raw.get("description", ""),
            "tool_material": raw["tool_material"],
            "diameter_mm": entry.diameter_mm,
            "flutes": raw["flutes"],
            "stickout_mm": raw["stickout_mm"],
            "flute_length_mm": raw.get("flute_length_mm"),
            **({"helix_angle_deg": raw["helix_angle_deg"]} if "helix_angle_deg" in raw else {}),
            "modulus_gpa": raw.get("modulus_gpa"),
            "ballnose": raw.get("ballnose", False),
            "max_deflection_mm": raw.get("max_deflection_mm", 0.0254),
            "tool_number": entry.tool_number,
            "family": raw.get("family", "flat_endmill"),
            "status": raw.get("status", "draft"),
            "manufacturer": raw.get("manufacturer", ""),
            "product_name": raw.get("product_name", ""),
            "product_url": raw.get("product_url", ""),
            "coating": raw.get("coating", ""),
            "source_label": entry.label,
            "notes": raw.get("notes", ""),
            "tags": raw.get("tags", []),
            "material_adjustments": raw.get("material_adjustments", {}),
            "material_overrides": raw.get("material_overrides", {}),
            "corner_radius_mm": raw.get("corner_radius_mm"),
            "tip_diameter_mm": raw.get("tip_diameter_mm"),
            "shank_diameter_mm": raw.get("shank_diameter_mm"),
            "shoulder_length_mm": raw.get("shoulder_length_mm"),
            "included_angle_deg": raw.get("included_angle_deg"),
            "geometry_sources": {
                **raw.get("geometry_sources", {}),
                "diameter_mm": {"source": f"tool_table.T{entry.tool_number}.diameter", "basis": "profile", "unit": "mm"},
            },
        },
        tool_id=f"t{entry.tool_number}",
    )
    return tool


def _parse_material_adjustments(data: dict[str, Any]) -> dict[str, ToolMaterialAdjustment]:
    adjustments: dict[str, ToolMaterialAdjustment] = {}
    for material_name, values in data.items():
        adjustments[material_name.lower()] = ToolMaterialAdjustment(
            surface_speed_scale=float(values.get("surface_speed_scale", 1.0)),
            chipload_scale=float(values.get("chipload_scale", 1.0)),
        )
    return adjustments


def _parse_material_overrides(data: dict[str, Any]) -> dict[str, ToolMaterialOverride]:
    overrides: dict[str, ToolMaterialOverride] = {}
    for material_name, values in data.items():
        surface_speed = None
        chipload = None
        if "surface_speed_m_min" in values:
            surface_speed = Range(
                minimum=float(values["surface_speed_m_min"]["min"]),
                maximum=float(values["surface_speed_m_min"]["max"]),
            )
        if "chipload_mm" in values:
            chipload = Range(
                minimum=float(values["chipload_mm"]["min"]),
                maximum=float(values["chipload_mm"]["max"]),
            )
        overrides[material_name.lower()] = ToolMaterialOverride(
            surface_speed_m_min=surface_speed,
            chipload_mm=chipload,
        )
    return overrides


def _missing_tool_fields(entry: ToolTableEntry, raw: dict[str, Any] | None) -> list[str]:
    missing: list[str] = []
    if entry.diameter_mm is None:
        missing.append("diameter_mm (tool.tbl)")
    if raw is None:
        return ["flutes", "tool_material", "stickout_mm", *missing]
    for field_name in ("flutes", "tool_material", "stickout_mm"):
        if field_name not in raw:
            missing.append(field_name)
    return missing


def _maybe_float(raw: str | None) -> float | None:
    if raw is None:
        return None
    return float(raw)


def _scale_range(value_range: Range, scale: float) -> Range:
    return Range(
        minimum=value_range.minimum * scale,
        maximum=value_range.maximum * scale,
    )


def _tool_geometry_fields(data: dict[str, Any]) -> dict[str, Any]:
    fields = {}
    sources = {name: GeometrySource(**value) for name, value in data.get("geometry_sources", {}).items()}
    for name in ("corner_radius_mm", "tip_diameter_mm", "included_angle_deg", "shank_diameter_mm", "shoulder_length_mm"):
        raw = data.get(name)
        if isinstance(raw, bool):
            raise ValueError(f"{name} must be numeric")
        fields[name] = None if raw is None else float(raw)
    for name in ("diameter_mm", "stickout_mm", "flute_length_mm", "helix_angle_deg",
                 "corner_radius_mm", "tip_diameter_mm", "included_angle_deg"):
        if data.get(name) is not None:
            sources.setdefault(name, GeometrySource(f"profile.{name}", "profile", "degrees" if name.endswith("_deg") else "mm"))
    if data.get("helix_angle_deg") is None:
        sources.setdefault("helix_angle_deg", GeometrySource("legacy helix default", "default", "degrees"))
    fields["geometry_sources"] = sources
    return fields
