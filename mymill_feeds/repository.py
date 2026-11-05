from __future__ import annotations

import os
import re
import tempfile
from dataclasses import asdict, replace
from importlib import resources
from pathlib import Path
from typing import Any

import yaml

from .models import (
    MachineProfile,
    MaterialProfile,
    Range,
    ToolFamilyProfile,
    ToolMaterialAdjustment,
    ToolMaterialOverride,
    ToolProfile,
    ToolingRecommendation,
)
from .profiles import (
    _tool_geometry_fields,
    _build_machine_profile,
    _build_material_profile,
    _build_tool_family_profile,
    _parse_material_adjustments,
    _parse_material_overrides,
    clear_profile_cache,
    config_root,
)


SLUG_PATTERN = re.compile(r"[^a-z0-9]+")
_KIND_LABELS = {"machines": "machine", "materials": "material", "tool_families": "tool family", "strategies": "strategy"}


def _builtin_path(kind: str, record_id: str) -> Any:
    return resources.files("mymill_feeds") / "profiles" / kind / f"{record_id}.yaml"


class RepositoryError(RuntimeError):
    pass


class ValidationError(RepositoryError):
    pass


class ReferentialIntegrityError(RepositoryError):
    pass


class YamlRepository:
    """Profiles in the config checkout, over chipwise's built-in profiles.

    Reads use the config checkout's file when there is one and the built-in
    profile otherwise, as the calculator does. Saves always go to the config
    checkout, so editing a built-in creates an override there, and deleting
    an override goes back to the built-in. Built-in profiles cannot be deleted.
    """

    def __init__(self, root: Path | None = None) -> None:
        self.root = root or config_root()
        self.profile_root = self.root / "mymill_feeds" / "profiles"
        self.tool_database_path = self.root / "mymill_feeds" / "data" / "tools.yaml"

    def list_machines(self) -> list[str]:
        return self._list_profiles("machines")

    def list_materials(self) -> list[str]:
        return self._list_profiles("materials")

    def list_tool_families(self) -> list[str]:
        return self._list_profiles("tool_families")

    def list_strategies(self) -> list[str]:
        return self._list_profiles("strategies")

    def list_tools(self) -> list[str]:
        return sorted(self._load_tool_database())

    def get_machine(self, record_id: str) -> MachineProfile:
        path = self._read_path("machines", record_id)
        if path is None:
            raise FileNotFoundError(f"unknown machine '{record_id}'")
        return _build_machine_profile(self._load_yaml(path))

    def get_material(self, record_id: str) -> MaterialProfile:
        path = self._read_path("materials", record_id)
        if path is None:
            raise FileNotFoundError(f"unknown material '{record_id}'")
        return _build_material_profile(self._load_yaml(path))

    def get_tool_family(self, record_id: str) -> ToolFamilyProfile:
        path = self._read_path("tool_families", record_id)
        if path is None:
            raise FileNotFoundError(f"unknown tool family '{record_id}'")
        return _build_tool_family_profile(self._load_yaml(path))

    def is_builtin(self, kind: str, record_id: str) -> bool:
        """True when chipwise ships a profile with this name."""
        return _builtin_path(kind, record_id).is_file()

    def is_override(self, kind: str, record_id: str) -> bool:
        """True when the config checkout replaces a built-in profile of this name."""
        return self.is_builtin(kind, record_id) and self._profile_path(kind, record_id).exists()

    def get_tool(self, record_id: str) -> ToolProfile:
        database = self._load_tool_database()
        if record_id not in database:
            available = ", ".join(sorted(database))
            raise FileNotFoundError(f"unknown tool id '{record_id}'. Available: {available}")
        return database[record_id]

    def save_machine(self, record_id: str, machine: MachineProfile) -> None:
        self._validate_id(record_id)
        if record_id != machine.name:
            raise ValidationError("machine record id must match machine.name")
        self._atomic_write_yaml(self._profile_path("machines", record_id), _machine_to_dict(machine))

    def save_material(self, record_id: str, material: MaterialProfile) -> None:
        self._validate_id(record_id)
        if record_id != material.name:
            raise ValidationError("material record id must match material.name")
        self._atomic_write_yaml(self._profile_path("materials", record_id), _material_to_dict(material))

    def save_tool_family(self, record_id: str, family: ToolFamilyProfile) -> None:
        self._validate_id(record_id)
        if record_id != family.name:
            raise ValidationError("tool family record id must match family.name")
        self._atomic_write_yaml(self._profile_path("tool_families", record_id), _tool_family_to_dict(family))

    def save_tool(self, record_id: str, tool: ToolProfile) -> None:
        self._validate_id(record_id)
        if record_id != (tool.tool_id or record_id):
            raise ValidationError("tool record id must match tool.tool_id")
        self._validate_family_exists(tool.family)
        database = self._load_tool_database_raw()
        database["tools"][record_id] = _tool_to_dict(tool, record_id)
        self._atomic_write_yaml(self.tool_database_path, database)

    def duplicate_machine(self, source_id: str, new_id: str) -> MachineProfile:
        self._validate_id(new_id)
        machine = self.get_machine(source_id)
        duplicated = replace(machine, name=new_id)
        self.save_machine(new_id, duplicated)
        return duplicated

    def duplicate_material(self, source_id: str, new_id: str) -> MaterialProfile:
        self._validate_id(new_id)
        material = self.get_material(source_id)
        duplicated = replace(material, name=new_id)
        self.save_material(new_id, duplicated)
        return duplicated

    def duplicate_tool_family(self, source_id: str, new_id: str) -> ToolFamilyProfile:
        self._validate_id(new_id)
        family = self.get_tool_family(source_id)
        duplicated = ToolFamilyProfile(
            name=new_id,
            geometry=family.geometry,
            ballnose=family.ballnose,
            description=family.description,
            material_adjustments=family.material_adjustments,
        )
        self.save_tool_family(new_id, duplicated)
        return duplicated

    def duplicate_tool(self, source_id: str, new_id: str) -> ToolProfile:
        self._validate_id(new_id)
        tool = self.get_tool(source_id)
        duplicated = replace(tool, tool_id=new_id)
        self.save_tool(new_id, duplicated)
        return duplicated

    def delete_machine(self, record_id: str) -> None:
        self._delete_profile("machines", record_id)

    def delete_tool(self, record_id: str) -> None:
        database = self._load_tool_database_raw()
        if record_id not in database["tools"]:
            raise FileNotFoundError(f"unknown tool id '{record_id}'")
        del database["tools"][record_id]
        self._atomic_write_yaml(self.tool_database_path, database)

    def delete_tool_family(self, record_id: str) -> None:
        dependents = [tool_id for tool_id, tool in self._load_tool_database().items() if tool.family == record_id]
        if dependents:
            joined = ", ".join(sorted(dependents))
            raise ReferentialIntegrityError(f"tool family '{record_id}' is referenced by tools: {joined}")
        self._delete_profile("tool_families", record_id)

    def delete_material(self, record_id: str) -> None:
        tool_refs: list[str] = []
        for tool_id, tool in self._load_tool_database().items():
            if record_id in tool.material_adjustments or record_id in tool.material_overrides:
                tool_refs.append(tool_id)
        family_refs: list[str] = []
        for family_id in self.list_tool_families():
            family = self.get_tool_family(family_id)
            if record_id in family.material_adjustments:
                family_refs.append(family_id)
        if tool_refs or family_refs:
            refs = []
            if tool_refs:
                refs.append(f"tools: {', '.join(sorted(tool_refs))}")
            if family_refs:
                refs.append(f"families: {', '.join(sorted(family_refs))}")
            raise ReferentialIntegrityError(f"material '{record_id}' is referenced by {'; '.join(refs)}")
        self._delete_profile("materials", record_id)

    def tool_material_options(self) -> list[str]:
        values = set()
        for tool_id in self.list_tools():
            values.add(self.get_tool(tool_id).tool_material)
        for material_id in self.list_materials():
            values.update(self.get_material(material_id).tooling)
        return sorted(values)

    def manufacturer_options(self) -> list[str]:
        return sorted({tool.manufacturer for tool in self._load_tool_database().values() if tool.manufacturer})

    def coating_options(self) -> list[str]:
        return sorted({tool.coating for tool in self._load_tool_database().values() if tool.coating})

    def next_valid_selection(self, kind: str, current_id: str | None = None) -> str | None:
        options = {
            "machines": self.list_machines(),
            "materials": self.list_materials(),
            "tool_families": self.list_tool_families(),
            "tools": self.list_tools(),
            "strategies": self.list_strategies(),
        }[kind]
        if not options:
            return None
        if current_id in options:
            return current_id
        return options[0]

    def slugify(self, name: str) -> str:
        slug = SLUG_PATTERN.sub("_", name.strip().lower()).strip("_")
        return slug or "record"

    def _profile_path(self, kind: str, record_id: str) -> Path:
        """Where this record is saved: always the config checkout."""
        return self.profile_root / kind / f"{record_id}.yaml"

    def _profile_dir(self, kind: str) -> Path:
        return self.profile_root / kind

    def _read_path(self, kind: str, record_id: str) -> Any:
        local = self._profile_path(kind, record_id)
        if local.exists():
            return local
        builtin = _builtin_path(kind, record_id)
        return builtin if builtin.is_file() else None

    def _list_profiles(self, kind: str) -> list[str]:
        names = {path.stem for path in self._profile_dir(kind).glob("*.yaml")}
        builtin_dir = resources.files("mymill_feeds") / "profiles" / kind
        if builtin_dir.is_dir():
            names.update(item.name[: -len(".yaml")] for item in builtin_dir.iterdir() if item.name.endswith(".yaml"))
        return sorted(names)

    def _delete_profile(self, kind: str, record_id: str) -> None:
        path = self._profile_path(kind, record_id)
        if not path.exists():
            if self.is_builtin(kind, record_id):
                raise RepositoryError(
                    f"'{record_id}' is a built-in chipwise {_KIND_LABELS[kind]} profile and cannot be deleted"
                )
            raise FileNotFoundError(f"unknown {kind[:-1]} '{record_id}'")
        path.unlink()
        clear_profile_cache()

    def _load_tool_database_raw(self) -> dict[str, Any]:
        if not self.tool_database_path.exists():
            return {"tools": {}}
        with self.tool_database_path.open("r", encoding="utf-8") as handle:
            return yaml.safe_load(handle) or {"tools": {}}

    def _load_tool_database(self) -> dict[str, ToolProfile]:
        raw = self._load_tool_database_raw()
        return {
            str(tool_id): self._build_tool_profile_local(str(tool_id), tool_data)
            for tool_id, tool_data in raw.get("tools", {}).items()
        }

    def _load_yaml(self, path: Path) -> dict[str, Any]:
        with path.open("r", encoding="utf-8") as handle:
            return yaml.safe_load(handle) or {}

    def _build_tool_profile_local(self, tool_id: str, data: dict[str, Any]) -> ToolProfile:
        family_name = str(data.get("family", "flat_endmill"))
        family_path = self._read_path("tool_families", family_name)
        if family_path is None:
            raise FileNotFoundError(f"unknown tool family '{family_name}'")
        family = _build_tool_family_profile(self._load_yaml(family_path))
        return ToolProfile(
            name=data.get("name", tool_id),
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

    def _validate_id(self, record_id: str) -> None:
        if self.slugify(record_id) != record_id:
            raise ValidationError("record ids must be lowercase snake_case")

    def _validate_family_exists(self, family_id: str) -> None:
        if family_id not in self.list_tool_families():
            raise ValidationError(f"unknown tool family '{family_id}'")

    def _atomic_write_yaml(self, path: Path, payload: dict[str, Any]) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        fd, temp_path = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".tmp", dir=path.parent)
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as handle:
                yaml.safe_dump(payload, handle, sort_keys=False, default_flow_style=False)
            os.replace(temp_path, path)
        finally:
            if os.path.exists(temp_path):
                os.unlink(temp_path)
        clear_profile_cache()


def _machine_to_dict(machine: MachineProfile) -> dict[str, Any]:
    payload: dict[str, Any] = {
        "name": machine.name,
        "description": machine.description,
        "min_rpm": machine.min_rpm,
        "max_rpm": machine.max_rpm,
        "peak_torque_rpm": machine.peak_torque_rpm,
        "max_feed_mm_min": machine.max_feed_mm_min,
        "spindle_power_kw": machine.spindle_power_kw,
        "power_scale": machine.power_scale,
        "torque_scale": machine.torque_scale,
        "surface_speed_scale": machine.surface_speed_scale,
        "chipload_scale": machine.chipload_scale,
    }
    if machine.max_thrust_n is not None:
        payload["max_thrust_n"] = machine.max_thrust_n
    if machine.max_accel_mm_s2 is not None:
        payload["max_accel_mm_s2"] = machine.max_accel_mm_s2
    if machine.energy_factors:
        payload["energy_factors"] = dict(machine.energy_factors)
    if machine.holder_compliance_um_per_n:
        payload["holder_compliance_um_per_n"] = machine.holder_compliance_um_per_n
    if machine.speed_ranges:
        payload["speed_ranges"] = [
            {key: value for key, value in asdict(item).items() if value is not None}
            for item in machine.speed_ranges
        ]
    return payload


def _material_to_dict(material: MaterialProfile) -> dict[str, Any]:
    tooling: dict[str, Any] = {}
    for tool_material, recommendation in sorted(material.tooling.items()):
        tooling[tool_material] = {
            "surface_speed_m_min": {
                "min": recommendation.surface_speed_m_min.minimum,
                "max": recommendation.surface_speed_m_min.maximum,
            },
            "chipload_ratio": {
                "min": recommendation.chipload_ratio.minimum,
                "max": recommendation.chipload_ratio.maximum,
            },
        }
    return {
        "name": material.name,
        "description": material.description,
        "unit_power_kw_per_cm3_min": material.unit_power_kw_per_cm3_min,
        "chip_thickness_exponent": material.chip_thickness_exponent,
        "tooling": tooling,
    }


def _tool_family_to_dict(family: ToolFamilyProfile) -> dict[str, Any]:
    return {
        "name": family.name,
        "geometry": family.geometry,
        "ballnose": family.ballnose,
        "description": family.description,
        "material_adjustments": _material_adjustments_to_dict(family.material_adjustments),
    }


def _tool_to_dict(tool: ToolProfile, record_id: str) -> dict[str, Any]:
    payload: dict[str, Any] = {
        "name": tool.name,
        "description": tool.description,
        "family": tool.family,
        "status": tool.status,
        "manufacturer": tool.manufacturer,
        "product_name": tool.product_name,
        "product_url": tool.product_url,
        "coating": tool.coating,
        "tool_number": tool.tool_number,
        "source_label": tool.source_label,
        "tool_material": tool.tool_material,
        "diameter_mm": tool.diameter_mm,
        "flutes": tool.flutes,
        "stickout_mm": tool.stickout_mm,
        "corner_radius_mm": tool.corner_radius_mm,
        "tip_diameter_mm": tool.tip_diameter_mm,
        "included_angle_deg": tool.included_angle_deg,
        "shank_diameter_mm": tool.shank_diameter_mm,
        "shoulder_length_mm": tool.shoulder_length_mm,
        "geometry_sources": {name: asdict(source) for name, source in tool.geometry_sources.items()},
        "flute_length_mm": tool.flute_length_mm,
        "helix_angle_deg": tool.helix_angle_deg,
        "modulus_gpa": tool.modulus_gpa,
        "ballnose": tool.ballnose,
        "max_deflection_mm": tool.max_deflection_mm,
        "notes": tool.notes,
        "tags": list(tool.tags),
        "material_adjustments": _material_adjustments_to_dict(tool.material_adjustments),
        "material_overrides": _material_overrides_to_dict(tool.material_overrides),
    }
    cleaned = {key: value for key, value in payload.items() if value not in ("", [], {}, None) or key in {"tool_number", "flute_length_mm", "modulus_gpa"}}
    cleaned["tool_id"] = record_id
    cleaned.pop("tool_id")
    return cleaned


def _material_adjustments_to_dict(adjustments: dict[str, ToolMaterialAdjustment]) -> dict[str, Any]:
    payload: dict[str, Any] = {}
    for material_name, adjustment in sorted(adjustments.items()):
        payload[material_name] = {
            "surface_speed_scale": adjustment.surface_speed_scale,
            "chipload_scale": adjustment.chipload_scale,
        }
    return payload


def _material_overrides_to_dict(overrides: dict[str, ToolMaterialOverride]) -> dict[str, Any]:
    payload: dict[str, Any] = {}
    for material_name, override in sorted(overrides.items()):
        item: dict[str, Any] = {}
        if override.surface_speed_m_min is not None:
            item["surface_speed_m_min"] = {
                "min": override.surface_speed_m_min.minimum,
                "max": override.surface_speed_m_min.maximum,
            }
        if override.chipload_mm is not None:
            item["chipload_mm"] = {
                "min": override.chipload_mm.minimum,
                "max": override.chipload_mm.maximum,
            }
        payload[material_name] = item
    return payload
