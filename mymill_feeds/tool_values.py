"""Tool values the calculator needs, and which of them are missing or assumed.

Pure contract shared by the engine and the Fusion add-in (which loads this
file by path, so it must not use package-relative imports). Values a person
enters for a tool are stored on the Fusion tool as the
``MymillCuttingData/tool-values-v1`` attribute and passed to the engine as
``tool_values``; they take precedence over the tool's own JSON fields.
"""
import math

GROUP = "MymillCuttingData"
KEY = "tool-values-v1"
TOOL_MATERIALS = ("carbide", "hss")

# key: (label, kind, minimum, maximum). Lengths are millimeters.
FIELDS = {
    "stickout_mm": ("Stickout", "length", 0.1, 1000.0),
    "flute_length_mm": ("Flute length", "length", 0.01, 1000.0),
    "flutes": ("Flute count", "count", 1, 64),
    "tool_material": ("Tool material", "choice", None, None),
    "helix_angle_deg": ("Helix angle", "angle", 0.0, 89.0),
    "included_angle_deg": ("Included angle", "angle", 0.01, 179.99),
    "tip_diameter_mm": ("Tip diameter", "length", 0.0, 1000.0),
}


def validate_values(values):
    """Clean a {key: value} mapping; unknown keys and bad values are rejected."""
    if not isinstance(values, dict):
        raise ValueError("Tool values must be an object")
    clean = {}
    for key, value in values.items():
        if key not in FIELDS:
            raise ValueError(f"Unknown tool value: {key}")
        label, kind, low, high = FIELDS[key]
        if value is None:
            continue
        if kind == "choice":
            if value not in TOOL_MATERIALS:
                raise ValueError(f"{label} must be one of: {', '.join(TOOL_MATERIALS)}")
            clean[key] = value
            continue
        if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
            raise ValueError(f"{label} must be a number")
        if kind == "count":
            if value != int(value):
                raise ValueError(f"{label} must be a whole number")
            value = int(value)
        if not low <= value <= high:
            raise ValueError(f"{label} must be between {low:g} and {high:g}")
        clean[key] = value
    return clean


def validate_attribute(data):
    if not isinstance(data, dict) or data.get("version") != 1:
        raise ValueError("Unsupported saved tool values")
    return {"version": 1, "values": validate_values(data.get("values", {}))}


def apply_values(record, values):
    """The tool record with entered values placed where the engine reads first."""
    clean = validate_values(values or {})
    if not clean:
        return record
    merged = dict(record)
    merged.update(clean)
    return merged


def tool_label(record):
    post = record.get("post-process") or {}
    number = post.get("number") if isinstance(post, dict) else None
    if isinstance(number, (int, float)) and not isinstance(number, bool):
        return f"T{int(number)}"
    return "This tool"


class MissingToolValues(ValueError):
    """The calculation needs tool values the tool does not have."""

    def __init__(self, record, report):
        missing = [row["label"].lower() for row in report if row["status"] == "missing"]
        names = missing[0] if len(missing) == 1 else ", ".join(missing[:-1]) + " and " + missing[-1]
        super().__init__(f"{tool_label(record)} has no {names}. Enter it on the card to calculate.")
        self.payload = {"tool_values": report}


def report(tool, warnings, entered, *, required=True, require_contact_geometry=False):
    """One row per field: status is entered, tool, assumed or missing.

    ``value`` is the value the engine used (or would suggest) in millimeters,
    degrees, a count, or a tool-material name. With ``required`` false, values
    that would block a load-model calculation are only marked assumed.
    """
    entered = entered or {}
    sources = tool.geometry_sources
    rows = []

    def row(key, status, value, note=""):
        label, kind, _, _ = FIELDS[key]
        if status == "missing" and not required:
            status = "assumed"
        rows.append({"key": key, "label": label, "kind": kind, "status": status, "value": value, "note": note})

    stickout = sources.get("stickout_mm")
    if "stickout_mm" in entered:
        row("stickout_mm", "entered", tool.stickout_mm)
    elif stickout is not None and stickout.basis == "estimated":
        row("stickout_mm", "missing", tool.stickout_mm, "Estimate: the larger of 3 x diameter and 1.5 x flute length")
    elif stickout is not None and stickout.basis == "legacy_proxy":
        row("stickout_mm", "assumed", tool.stickout_mm, "Body length used as stickout")
    else:
        row("stickout_mm", "tool", tool.stickout_mm)

    if "flute_length_mm" in entered:
        row("flute_length_mm", "entered", tool.flute_length_mm)
    elif not tool.flute_length_mm:
        row("flute_length_mm", "missing", None)
    else:
        row("flute_length_mm", "tool", tool.flute_length_mm)

    if "flutes" in entered:
        row("flutes", "entered", tool.flutes)
    elif any("missing flute count" in w for w in warnings):
        row("flutes", "missing", tool.flutes, "Assumed 2 flutes")
    else:
        row("flutes", "tool", tool.flutes)

    if "tool_material" in entered:
        row("tool_material", "entered", tool.tool_material)
    elif any("tool material not specified" in w for w in warnings):
        row("tool_material", "missing", tool.tool_material, "Fusion's body material is blank or generic")
    else:
        row("tool_material", "tool", tool.tool_material)

    helix = sources.get("helix_angle_deg")
    if "helix_angle_deg" in entered:
        row("helix_angle_deg", "entered", tool.helix_angle_deg)
    elif helix is not None and helix.basis == "default":
        row("helix_angle_deg", "assumed", tool.helix_angle_deg, "Fusion tools have no helix field")
    else:
        row("helix_angle_deg", "tool", tool.helix_angle_deg)
    if require_contact_geometry and tool.family == "chamfer_mill":
        for key in ("included_angle_deg", "tip_diameter_mm"):
            value = getattr(tool, key)
            row(key, "entered" if key in entered else "missing" if value is None else "tool", value,
                "Declare the cutter's full included angle; Fusion's TA field is ambiguous."
                if key == "included_angle_deg" else "Zero means a pointed tip.")
    return rows
