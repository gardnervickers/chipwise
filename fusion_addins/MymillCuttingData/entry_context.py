"""Normalize Fusion's operation entry controls without importing its SDK.

CAM floats use centimeters for length, degrees for angle, and mm/min for
feed. Tool preset ramp controls do not identify the operation's entry phase.
"""
import math


def ramp_context(strategy, schema):
    controls = {row["name"]: row for row in schema}

    def number(name, unit_type, *, active=True, scale=1.0):
        row = controls.get(name)
        if not row or row.get("unit_type") != unit_type:
            return None
        if active and row.get("enabled") is not True:
            return None
        value = row.get("value")
        if isinstance(value, bool) or not isinstance(value, (int, float)):
            return None
        converted = float(value) * scale
        return converted if math.isfinite(converted) else None

    enabled = controls.get("doRamp", {}).get("value")
    if not isinstance(enabled, bool):
        enabled = None
    type_row = controls.get("rampType", {})
    kind = type_row.get("value") if type_row.get("enabled") is True else None
    if not isinstance(kind, str) or not kind:
        kind = None
    return {
        "enabled": enabled,
        "type": kind,
        "angle_deg": number("rampAngle", 2),
        "min_center_diameter_mm": number("minimumRampDiameter", 1, scale=10),
        "max_center_diameter_mm": number("helicalRampDiameter", 1, scale=10),
        "taper_angle_deg": number("rampTaperAngle", 2),
        "max_stepdown_mm": number("maximumRampZStepdown", 1, scale=10),
        "source_feed_mm_min": number("tool_feedRamp", 3, active=False),
        "feed_reference": "tool_center_3d" if strategy in {"adaptive", "adaptive2d"} else None,
    }
