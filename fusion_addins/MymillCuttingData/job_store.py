"""Palette choices saved in the Fusion document as Chipwise attributes.

A setup carries ``MymillCuttingData/setup-v1`` (its material) and an
operation carries ``MymillCuttingData/operation-v1`` (the bounds and modes
set in the palette). Intensity has its own attribute (intensity_store.py).
Values are a flat JSON object of strings, numbers, booleans and nulls, plus
an optional ``bound_modes`` object of the same, so a reopened or shared .f3d
keeps them.
"""
import json
import math

GROUP = "MymillCuttingData"
KEYS = {"setup": "setup-v1", "operation": "operation-v1"}
MAX_BYTES = 4000


def _scalar(value):
    if value is None or isinstance(value, (bool, str)):
        return value if not isinstance(value, str) or len(value) <= 200 else None
    if isinstance(value, (int, float)) and math.isfinite(value):
        return value
    raise ValueError("Saved settings must be text, finite numbers, true/false or empty")


def clean(value):
    """A cleaned settings object, or None for nothing saved."""
    if value is None:
        return None
    if not isinstance(value, dict):
        raise ValueError("Saved settings must be an object")
    out = {}
    for key, item in value.items():
        if not isinstance(key, str) or not key or len(key) > 80:
            raise ValueError("Invalid saved setting name")
        if key == "bound_modes":
            if not isinstance(item, dict):
                raise ValueError("Invalid bound modes")
            out[key] = {k: _scalar(v) for k, v in item.items() if isinstance(k, str) and len(k) <= 80}
        else:
            out[key] = _scalar(item)
    if len(json.dumps(out, sort_keys=True)) > MAX_BYTES:
        raise ValueError("Saved settings are too large")
    return out or None


def read(entity, kind):
    """The saved settings, or None when there are none or they cannot be read."""
    try:
        attribute = entity.attributes.itemByName(GROUP, KEYS[kind])
        return clean(json.loads(attribute.value)) if attribute else None
    except (AttributeError, RuntimeError, TypeError, ValueError):
        return None


def write(entity, kind, value):
    """Save settings, or remove them when empty. Returns what reads back."""
    data = clean(value)
    attribute = entity.attributes.itemByName(GROUP, KEYS[kind])
    if data is None:
        if attribute:
            attribute.deleteMe()
    else:
        entity.attributes.add(GROUP, KEYS[kind], json.dumps(data, sort_keys=True))
    saved = read(entity, kind)
    if saved != data:
        raise ValueError("Saved settings could not be read back")
    return saved
